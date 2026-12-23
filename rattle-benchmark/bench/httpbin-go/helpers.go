package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"regexp"
	"strconv"
	"strings"
)

const asciiArt = `
    -=[ teapot ]=-

       _...._
     .'  _ _ ` + "`" + `.
    | ."` + "`" + ` ^ ` + "`" + `". _,
    \_;` + "`" + `"---"` + "`" + `|//
      |       ;/
      \_     _/
        ` + "`" + `"""` + "`" + `
`

const angryASCII = `
          .-''''''-.
        .' _      _ '.
       /   O      O   \
      :                :
      |                |
      :       __       :
       \  .-"` + "`" + `  ` + "`" + `"-.  /
        '.          .'
          '-......-'
     YOU SHOULDN'T BE HERE
`

// unsupportedMediaBody is the 406 body, as json.dumps writes it.
const unsupportedMediaBody = `{"message": "Client did not request a supported media type.", "accept": ["image/webp", "image/svg+xml", "image/jpeg", "image/png", "image/*"]}`

const robotsTxt = "User-agent: *\nDisallow: /deny\n"

const redirectLocation = "/redirect/1"

// renderableMediaTypes are types a browser renders as a document or runs as
// script; /response-headers refuses them (and any +xml subtype).
var renderableMediaTypes = setOf(
	"text/html", "application/xhtml+xml", "image/svg+xml", "text/xml",
	"application/xml", "application/javascript", "application/x-javascript",
	"application/ecmascript", "application/x-ecmascript", "text/javascript",
	"text/ecmascript", "text/x-ecmascript", "text/x-javascript", "text/jscript",
	"text/livescript", "text/javascript1.0", "text/javascript1.1",
	"text/javascript1.2", "text/javascript1.3", "text/javascript1.4",
	"text/javascript1.5",
)

// reservedResponseHeaders are headers /response-headers will not set.
var reservedResponseHeaders = setOf(
	"content-length", "transfer-encoding", "connection", "keep-alive",
	"proxy-connection", "te", "trailer", "upgrade", "refresh",
	"x-content-type-options",
)

var inertMediaTypes = setOf("text/plain", "application/json", "application/octet-stream")

var formMediaTypes = setOf("application/x-www-form-urlencoded", "application/x-url-encoded", "multipart/form-data")

func setOf(items ...string) map[string]bool {
	m := make(map[string]bool, len(items))
	for _, s := range items {
		m[s] = true
	}
	return m
}

func callerMayNotSet(header string) bool {
	h := strings.ToLower(header)
	return reservedResponseHeaders[h] || strings.HasPrefix(h, "proxy-")
}

const tokenChars = "!#$%&'*+-.^_`|~0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"

func isTokenChar(c rune) bool { return c < 0x80 && strings.ContainsRune(tokenChars, c) }

func allTokenChars(s string) bool {
	for _, c := range s {
		if !isTokenChar(c) {
			return false
		}
	}
	return true
}

var mediaParameter = regexp.MustCompile(`^[ \t]*;[ \t]*([` + regexp.QuoteMeta(tokenChars) + `]+)[ \t]*=[ \t]*([` +
	regexp.QuoteMeta(tokenChars) + `]+|"(?:[^"\\]|\\.)*")`)

// isMediaType reports whether value is one type/subtype with well-formed
// parameters.
func isMediaType(value string) bool {
	mediaType, rest, hasSemicolon := strings.Cut(value, ";")
	kind, subtype, slash := strings.Cut(strings.TrimSpace(mediaType), "/")
	if !slash || kind == "" || subtype == "" || !allTokenChars(kind+subtype) {
		return false
	}
	if hasSemicolon {
		rest = ";" + rest
	}
	seen := map[string]bool{}
	for strings.Trim(rest, " \t") != "" {
		m := mediaParameter.FindStringSubmatchIndex(rest)
		if m == nil {
			return strings.TrimSpace(rest) == ";"
		}
		name := strings.ToLower(rest[m[2]:m[3]])
		if seen[name] {
			return false
		}
		seen[name] = true
		rest = rest[m[1]:]
	}
	return true
}

// contentTypeRefusal returns why /response-headers must refuse the
// caller's Content-Type values, or "".
func contentTypeRefusal(values []string) string {
	if len(values) > 1 {
		return "only one Content-Type is allowed"
	}
	if len(values) == 0 {
		return ""
	}
	value := values[0]
	for _, c := range value {
		if (c < ' ' && c != '\t') || c >= 0x7f {
			return "the Content-Type is not a valid media type"
		}
	}
	if !isMediaType(value) {
		return "the Content-Type is not a valid media type"
	}
	if isRenderableMediaType(value) {
		return "this Content-Type is not allowed"
	}
	return ""
}

func baseMediaType(contentType string) string {
	before, _, _ := strings.Cut(contentType, ";")
	return strings.ToLower(strings.TrimSpace(before))
}

func isInertMediaType(contentType string) bool {
	return inertMediaTypes[baseMediaType(contentType)]
}

func isRenderableMediaType(contentType string) bool {
	mt := baseMediaType(contentType)
	return renderableMediaTypes[mt] || strings.HasSuffix(mt, "+xml")
}

// requestCookieHost is the request's host name, lower-cased, without port.
func requestCookieHost(ri *reqInfo) string {
	host := strings.ToLower(ri.r.Host)
	if strings.HasPrefix(host, "[") {
		h, _, _ := strings.Cut(host[1:], "]")
		return h
	}
	h, _, _ := strings.Cut(host, ":")
	return h
}

// pyLowerDomain lower-cases an attribute name; U+0130 is read as "i", as a
// simple case mapping does.
func pyLowerDomain(s string) string {
	return strings.ToLower(strings.ReplaceAll(s, "İ", "i"))
}

// setCookieError returns why /response-headers must refuse this Set-Cookie
// value, or "".
func setCookieError(value, host string) string {
	cookiePair, attributes, _ := strings.Cut(value, ";")
	name, cookieValue, hasEquals := strings.Cut(cookiePair, "=")
	cookieValue = strings.TrimSpace(cookieValue)
	if len(cookieValue) > 1 && cookieValue[0] == '"' && cookieValue[len(cookieValue)-1] == '"' {
		cookieValue = cookieValue[1 : len(cookieValue)-1]
	}
	name = strings.TrimSpace(name)
	bad := !hasEquals || name == "" || !allTokenChars(name)
	for _, c := range cookieValue {
		if c < ' ' || c > '~' || c == '"' || c == '\\' {
			bad = true
		}
	}
	if bad {
		return fmt.Sprintf(`invalid Set-Cookie "%s"`, value)
	}
	for _, attribute := range strings.Split(attributes, ";") {
		attrName, domain, _ := strings.Cut(attribute, "=")
		if pyLowerDomain(strings.TrimSpace(attrName)) != "domain" {
			continue
		}
		domain = strings.TrimSpace(domain)
		bare := strings.TrimPrefix(strings.ToLower(domain), ".")
		if host == "" || bare != host {
			return fmt.Sprintf(`Set-Cookie Domain must be the request host "%s", got "%s"`, host, domain)
		}
	}
	return ""
}

func jsonQuote(s string) string {
	b, _ := json.Marshal(s)
	return string(asciiJSON(b))
}

var integerRe = regexp.MustCompile(`^[+-]?[0-9]+$`)

// parseInteger parses a signed 64-bit decimal integer strictly.
func parseInteger(text string) (int64, error) {
	if !integerRe.MatchString(text) {
		return 0, fmt.Errorf("parsing %s: invalid syntax", jsonQuote(text))
	}
	v, err := strconv.ParseInt(text, 10, 64)
	if err != nil {
		return 0, fmt.Errorf("parsing %s: value out of range", jsonQuote(text))
	}
	return v, nil
}

var (
	decimalSeconds = regexp.MustCompile(`^[+-]?(?:\d(?:_?\d)*(?:\.(?:\d(?:_?\d)*)?)?|\.\d(?:_?\d)*)(?:[eE][+-]?\d(?:_?\d)*)?$`)
	hexSeconds     = regexp.MustCompile(`^[+-]?0[xX](?:_?[0-9a-fA-F])*(?:\.(?:[0-9a-fA-F](?:_?[0-9a-fA-F])*)?)?[pP][+-]?\d(?:_?\d)*$`)
	infSeconds     = regexp.MustCompile(`(?i)^[+-]?inf(?:inity)?$`)
)

// parseSeconds parses a number of seconds as httpbin.org reads one: decimal
// or hexadecimal with a p exponent, underscores between digits allowed.
func parseSeconds(text string) (float64, error) {
	outOfRange := fmt.Errorf("parsing %s: value out of range", jsonQuote(text))
	// Python returns float(text) here without the range check below.
	if infSeconds.MatchString(text) {
		if strings.HasPrefix(text, "-") {
			return math.Inf(-1), nil
		}
		return math.Inf(1), nil
	}
	mantissa := strings.TrimLeft(text, "+-")
	if len(mantissa) >= 2 {
		mantissa = mantissa[2:]
	} else {
		mantissa = ""
	}
	mantissa, _, _ = strings.Cut(mantissa, "p")
	mantissa, _, _ = strings.Cut(mantissa, "P")
	var value float64
	var err error
	switch {
	case decimalSeconds.MatchString(text):
		value, err = strconv.ParseFloat(strings.ReplaceAll(text, "_", ""), 64)
	case hexSeconds.MatchString(text) && strings.ContainsAny(mantissa, "0123456789abcdefABCDEF"):
		value, err = strconv.ParseFloat(normalizeHexFloat(strings.ReplaceAll(text, "_", "")), 64)
	default:
		return 0, fmt.Errorf("parsing %s: invalid syntax", jsonQuote(text))
	}
	if err != nil && !errors.Is(err, strconv.ErrRange) {
		return 0, fmt.Errorf("parsing %s: invalid syntax", jsonQuote(text))
	}
	if math.IsInf(value, 0) {
		return 0, outOfRange
	}
	return value, nil
}

// normalizeHexFloat gives Go's parser a digit on each side of the point,
// which Python's float.fromhex does not need ("0x.8p1", "0x1.p1", "0xp1").
func normalizeHexFloat(s string) string {
	sign := ""
	if s != "" && (s[0] == '+' || s[0] == '-') {
		sign, s = s[:1], s[1:]
	}
	s = s[2:]
	mant, exp, _ := strings.Cut(strings.ToLower(s), "p")
	intPart, frac, hasPoint := strings.Cut(mant, ".")
	if intPart == "" {
		intPart = "0"
	}
	if hasPoint && frac == "" {
		frac = "0"
	}
	if hasPoint {
		return sign + "0x" + intPart + "." + frac + "p" + exp
	}
	return sign + "0x" + intPart + "p" + exp
}

var statusDigits = regexp.MustCompile(`^[0-9]{1,3}$`)

// servableStatus is the status a caller may ask for with ?status=N: one
// plain number from 200 to 599 that allows a body (not 204, 205 or 3xx).
func servableStatus(value string) (int, bool) {
	if !statusDigits.MatchString(value) {
		return 0, false
	}
	status, _ := strconv.Atoi(value)
	if strconv.Itoa(status) != value {
		return 0, false
	}
	if status < 200 || status > 599 || status == 204 || status == 205 || (status >= 300 && status < 400) {
		return 0, false
	}
	return status, true
}

const statusRefusal = "invalid status: use a code from 200 to 599 that allows a body (not 204, 205 or 3xx)\n"

var digitsRe = regexp.MustCompile(`^[0-9]+$`)

// responseHeadersStatus reads /response-headers' ?status=N. It returns the
// status (0 for none) or why the request must be refused.
func responseHeadersStatus(ri *reqInfo) (int, string) {
	if !ri.args.Has("status") {
		return 0, ""
	}
	values := ri.args.GetAll("status")
	if len(values) != 1 || !digitsRe.MatchString(values[0]) {
		return 0, "status must be one number from 200 to 599"
	}
	status, ok := servableStatus(values[0])
	if !ok {
		return 0, "this status is not allowed"
	}
	for _, k := range ri.args.Keys() {
		lk := strings.ToLower(k)
		if lk == "location" || lk == "refresh" {
			return 0, "a header that redirects is not allowed with a status"
		}
	}
	return status, ""
}

// isTrueParam is an opt-in query flag: "1" or "true" in any case.
func isTrueParam(value string) bool {
	return value == "1" || strings.ToLower(value) == "true"
}

// wholeMilliseconds truncates seconds to whole milliseconds.
func wholeMilliseconds(seconds float64) float64 {
	return math.Trunc(seconds*1000) / 1000
}

type timing struct {
	name        string
	seconds     float64
	description string
}

func serverTiming(entries []timing) string {
	parts := make([]string, len(entries))
	for i, e := range entries {
		parts[i] = fmt.Sprintf(`%s;dur=%0.2f;desc="%s"`, e.name, e.seconds*1000, e.description)
	}
	return strings.Join(parts, ", ")
}

// redirectToArg reads a /redirect-to parameter: from the query (any case,
// first value), else from a urlencoded or multipart form body.
func redirectToArg(ri *reqInfo, name string) string {
	name = strings.ToLower(name)
	for _, p := range ri.args {
		if strings.ToLower(p.Key) == name {
			return p.Value
		}
	}
	method := ri.r.Method
	if method == "GET" || method == "HEAD" || !formMediaTypes[ri.mimetype] {
		return ""
	}
	fields := ri.form
	if ri.mimetype == "application/x-url-encoded" {
		fields = parseQSL(toValidUTF8(string(ri.body)))
	}
	for _, p := range fields {
		if strings.ToLower(p.Key) == name {
			return p.Value
		}
	}
	return ""
}

// cookieAttributeName is the lower-cased Name of an attr[Name] parameter.
func cookieAttributeName(key string) (string, bool) {
	if strings.HasPrefix(key, "attr[") && strings.HasSuffix(key, "]") && len(key) >= 6 {
		return pyLowerDomain(key[5 : len(key)-1]), true
	}
	return "", false
}

// cookieAttributes builds Set-Cookie attributes from attr[Name] parameters.
func cookieAttributes(ri *reqInfo) cookieOptions {
	o := cookieOptions{Path: "/", Secure: ri.secureCookie()}
	for _, key := range ri.args.Keys() {
		name, ok := cookieAttributeName(key)
		if !ok {
			continue
		}
		value := ri.args.Get(key)
		switch name {
		case "domain":
			o.Domain = value
		case "path":
			o.Path = value
		case "httponly":
			o.HttpOnly = isTrueParam(value)
		case "secure":
			o.Secure = isTrueParam(value)
		case "samesite":
			switch strings.ToLower(value) {
			case "strict", "lax", "none":
				o.SameSite = strings.ToUpper(value[:1]) + strings.ToLower(value[1:])
			}
		}
	}
	return o
}

// cookieDomainError is why /cookies/set or /cookies/delete must refuse the
// request: an attr[Domain] must be the request host.
func cookieDomainError(ri *reqInfo) string {
	host := requestCookieHost(ri)
	for _, key := range ri.args.Keys() {
		if name, ok := cookieAttributeName(key); !ok || name != "domain" {
			continue
		}
		for _, domain := range ri.args.GetAll(key) {
			bare := strings.TrimPrefix(strings.ToLower(domain), ".")
			if host == "" || bare != host {
				return fmt.Sprintf(`attr[Domain] must be the request host "%s", got "%s"`, host, domain)
			}
		}
	}
	return ""
}

// splitOutsideQuotes splits a header value on sep, except in quoted strings.
func splitOutsideQuotes(text string, sep byte) []string {
	var parts []string
	start, quoted := 0, false
	for i := 0; i < len(text); i++ {
		switch {
		case quoted && text[i] == '\\':
			i++
		case text[i] == '"':
			quoted = !quoted
		case text[i] == sep && !quoted:
			parts = append(parts, text[start:i])
			start = i + 1
		}
	}
	if start > len(text) {
		start = len(text)
	}
	return append(parts, text[start:])
}

var (
	pyFloatRe    = regexp.MustCompile(`^[+-]?(?:\d(?:_?\d)*(?:\.(?:\d(?:_?\d)*)?)?|\.\d(?:_?\d)*)(?:[eE][+-]?\d(?:_?\d)*)?$`)
	pyFloatSpecs = regexp.MustCompile(`(?i)^[+-]?(?:inf|infinity|nan)$`)
)

// pyFloat parses text as Python's float() does.
func pyFloat(text string) (float64, error) {
	s := strings.TrimSpace(text)
	if !pyFloatRe.MatchString(s) && !pyFloatSpecs.MatchString(s) {
		return 0, fmt.Errorf("could not convert string to float: %q", text)
	}
	v, err := strconv.ParseFloat(strings.ReplaceAll(s, "_", ""), 64)
	if err != nil && !errors.Is(err, strconv.ErrRange) {
		return 0, err
	}
	return v, nil
}

var pyIntRe = regexp.MustCompile(`^[+-]?\d(?:_?\d)*$`)

// pyInt parses text as Python's int() does; values beyond int64 saturate.
func pyInt(text string) (int64, error) {
	s := strings.TrimSpace(text)
	if !pyIntRe.MatchString(s) {
		return 0, fmt.Errorf("invalid literal for int(): %q", text)
	}
	v, err := strconv.ParseInt(strings.ReplaceAll(s, "_", ""), 10, 64)
	if err != nil && !errors.Is(err, strconv.ErrRange) {
		return 0, err
	}
	return v, nil
}

func quality(value string, hasValue bool) (float64, bool) {
	q, err := pyFloat(value)
	if err != nil || !hasValue || math.IsNaN(q) {
		return 0, false
	}
	return q, true
}

// acceptQuality is the q of an Accept entry: 1 without one, 0 if invalid.
func acceptQuality(params []string) float64 {
	for _, param := range params {
		name, value, _ := strings.Cut(param, "=")
		if strings.ToLower(strings.TrimSpace(name)) != "q" {
			continue
		}
		q, ok := quality(value, true)
		if ok && q >= 0 && q <= 1 {
			return q
		}
		return 0
	}
	return 1
}

// prefersJSON reports whether Accept ranks application/json above
// text/plain.
func prefersJSON(acceptValues []string) bool {
	jsonQ, textQ := 0.0, 0.0
	jsonPos, textPos := -1, -1
	position := 0
	for _, field := range acceptValues {
		for _, entry := range splitOutsideQuotes(field, ',') {
			position++
			parts := splitOutsideQuotes(entry, ';')
			q := acceptQuality(parts[1:])
			mt := strings.ToLower(strings.TrimSpace(parts[0]))
			if mt == "application/json" && (q > jsonQ || jsonPos < 0) {
				jsonQ, jsonPos = q, position
			} else if mt == "text/plain" && (q > textQ || textPos < 0) {
				textQ, textPos = q, position
			}
		}
	}
	return jsonQ > 0 && (jsonQ > textQ || (jsonQ == textQ && jsonPos < textPos))
}

// acceptsAnyType reports whether Accept has a */* range with q above 0.
func acceptsAnyType(accept string) bool {
	for _, mediaRange := range splitOutsideQuotes(accept, ',') {
		parts := splitOutsideQuotes(mediaRange, ';')
		if strings.TrimSpace(parts[0]) != "*/*" {
			continue
		}
		q := 1.0
		for _, param := range parts[1:] {
			name, value, hasValue := strings.Cut(param, "=")
			if strings.ToLower(strings.TrimSpace(name)) == "q" {
				v, ok := quality(value, hasValue)
				if !ok || v > 1 {
					q = 0
				} else {
					q = v
				}
			}
		}
		if q > 0 {
			return true
		}
	}
	return false
}

// statusCodeResponse is status_code(): an empty response with the given
// status, plus the extras some codes carry.
func statusCodeResponse(code int) *response {
	resp := textResponse(code, htmlType, "")
	switch code {
	case 301, 302, 303, 305, 307:
		resp.header.Set("Location", redirectLocation)
	case 401:
		resp.header.Set("WWW-Authenticate", `Basic realm="Fake Realm"`)
	case 402:
		resp.body = []byte("Fuck you, pay me!")
		resp.header.Set("X-More-Info", "http://vimeo.com/22053820")
	case 406:
		resp.body = []byte(unsupportedMediaBody)
		resp.header.Set("Content-Type", "application/json")
	case 407:
		resp.header.Set("Proxy-Authenticate", `Basic realm="Fake Realm"`)
	case 418:
		resp.body = []byte(asciiArt)
		resp.header.Set("X-More-Info", "http://tools.ietf.org/html/rfc2324")
	}
	return resp
}

var multiValuePart = regexp.MustCompile(`\s*(W/)?"?([^"]*)"?\s*`)

// parseMultiValueHeader splits an entity-tag list such as If-None-Match.
func parseMultiValueHeader(header string) []string {
	var out []string
	if header == "" {
		return out
	}
	for _, part := range strings.Split(header, ",") {
		if m := multiValuePart.FindStringSubmatch(part); m != nil {
			out = append(out, m[2])
		}
	}
	return out
}

func nextStaleAfterValue(staleAfter string) string {
	n, err := pyInt(staleAfter)
	if err != nil {
		return "never"
	}
	return strconv.FormatInt(n-1, 10)
}

// parseRequestRange reads a Range header: nil ends are open.
func parseRequestRange(text string) (left, right *int64) {
	text = strings.TrimSpace(text)
	if text == "" || !strings.HasPrefix(text, "bytes") {
		return nil, nil
	}
	components := strings.Split(text, "=")
	if len(components) != 2 {
		return nil, nil
	}
	ends := strings.Split(components[1], "-")
	if len(ends) > 1 {
		if v, err := pyInt(ends[1]); err == nil {
			right = &v
		}
	}
	if v, err := pyInt(ends[0]); err == nil {
		left = &v
	}
	return left, right
}

func getRequestRange(rangeHeader string, upperBound int64) (int64, int64) {
	left, right := parseRequestRange(rangeHeader)
	switch {
	case left == nil && right == nil:
		return 0, upperBound - 1
	case left == nil:
		return max(0, upperBound-*right), upperBound - 1
	case right == nil:
		return *left, upperBound - 1
	}
	return *left, *right
}
