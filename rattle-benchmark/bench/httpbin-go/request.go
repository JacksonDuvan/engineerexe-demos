package main

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"io"
	"mime"
	"mime/multipart"
	"net"
	"net/http"
	"sort"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"
)

// envHeaders are proxy headers hidden from echoes unless ?show_env is given.
var envHeaders = []string{
	"X-Varnish", "X-Request-Start", "X-Heroku-Queue-Depth", "X-Real-Ip",
	"X-Forwarded-Proto", "X-Forwarded-Protocol", "X-Forwarded-Ssl",
	"X-Heroku-Queue-Wait-Time", "X-Forwarded-For", "X-Heroku-Dynos-In-Use",
	"X-Forwarded-Port", "X-Request-Id", "Via", "Total-Route-Time", "Connect-Time",
}

// envCookies are tracking cookies hidden from /cookies unless ?show_env.
var envCookies = []string{
	"_gauges_unique", "_gauges_unique_year", "_gauges_unique_month",
	"_gauges_unique_day", "_gauges_unique_hour", "__utmz", "__utma", "__utmb",
}

// fileItem is one uploaded file of a multipart body.
type fileItem struct {
	Name        string
	ContentType string
	Content     []byte
}

// reqInfo is the parsed request: what Flask's request object offers.
type reqInfo struct {
	r        *http.Request
	body     []byte    // the raw body, as get_data() returns it
	data     []byte    // request.data: empty when the body was parsed as a form
	args     multiDict // query string
	form     multiDict // urlencoded or multipart fields (files excluded)
	files    []fileItem
	mimetype string
	rawOrder []string // header names in the order the client sent them
}

type ctxKey struct{}

func info(r *http.Request) *reqInfo {
	return r.Context().Value(ctxKey{}).(*reqInfo)
}

// withInfo reads the body and parses the query and form once per request.
func withInfo(r *http.Request) *http.Request {
	body, _ := io.ReadAll(r.Body)
	r.Body.Close()
	r.Body = io.NopCloser(bytes.NewReader(body))
	ri := &reqInfo{r: r, body: body, data: body, args: parseQSL(r.URL.RawQuery), rawOrder: rawHeaderOrder(r)}
	ct := r.Header.Get("Content-Type")
	mt, params, err := mime.ParseMediaType(ct)
	if err != nil {
		mt = strings.ToLower(strings.TrimSpace(strings.Split(ct, ";")[0]))
	}
	ri.mimetype = mt
	switch mt {
	case "application/x-www-form-urlencoded":
		ri.form = parseQSL(string(body))
		ri.data = nil
	case "multipart/form-data":
		ri.form, ri.files = parseMultipart(body, params["boundary"])
		ri.data = nil
	}
	return r.WithContext(context.WithValue(r.Context(), ctxKey{}, ri))
}

func parseMultipart(body []byte, boundary string) (multiDict, []fileItem) {
	var form multiDict
	var files []fileItem
	if boundary == "" {
		return form, files
	}
	mr := multipart.NewReader(bytes.NewReader(body), boundary)
	for {
		part, err := mr.NextRawPart()
		if err != nil {
			break
		}
		content, err := io.ReadAll(part)
		if err != nil {
			break
		}
		_, dparams, _ := mime.ParseMediaType(part.Header.Get("Content-Disposition"))
		name := dparams["name"]
		if _, isFile := dparams["filename"]; isFile {
			files = append(files, fileItem{name, part.Header.Get("Content-Type"), content})
		} else {
			form = append(form, pair{name, toValidUTF8(string(content))})
		}
	}
	return form, files
}

// remoteAddr is the client IP without its port.
func (ri *reqInfo) remoteAddr() string {
	host, _, err := net.SplitHostPort(ri.r.RemoteAddr)
	if err != nil {
		return ri.r.RemoteAddr
	}
	return host
}

func (ri *reqInfo) origin() string {
	if v, ok := ri.header("X-Forwarded-For"); ok {
		return v
	}
	return ri.remoteAddr()
}

// latin1 is how gunicorn decodes header bytes: each byte is one character.
func latin1(s string) string {
	for i := 0; i < len(s); i++ {
		if s[i] >= 0x80 {
			runes := make([]rune, len(s))
			for j := 0; j < len(s); j++ {
				runes[j] = rune(s[j])
			}
			return string(runes)
		}
	}
	return s
}

// header returns a request header as the WSGI environ holds it: repeated
// fields joined with ",", bytes decoded as latin-1.
func (ri *reqInfo) header(name string) (string, bool) {
	vals, ok := ri.r.Header[http.CanonicalHeaderKey(name)]
	if !ok {
		return "", false
	}
	return latin1(strings.Join(vals, ",")), true
}

// pyTitle is Python's str.title(): a letter is upper-cased after a
// non-letter, lower-cased otherwise.
func pyTitle(s string) string {
	var b strings.Builder
	prevLetter := false
	for _, c := range s {
		if unicode.IsLetter(c) {
			if prevLetter {
				b.WriteRune(unicode.ToLower(c))
			} else {
				b.WriteRune(unicode.ToUpper(c))
			}
			prevLetter = true
		} else {
			b.WriteRune(c)
			prevLetter = false
		}
	}
	return b.String()
}

// headerPairs lists the request headers as Werkzeug's EnvironHeaders
// yields them from gunicorn's environ: in the order the client sent them
// (a repeated name at its first position, values joined with ","), names
// title-cased, values decoded as latin-1, names with "_" dropped (gunicorn's
// header_map="drop"). Without the raw order, names are sorted.
func (ri *reqInfo) headerPairs() []pair {
	var names []string
	if ri.rawOrder != nil {
		names = ri.rawOrder
	} else {
		for k := range ri.r.Header {
			names = append(names, k)
		}
		if _, ok := ri.r.Header["Host"]; !ok && ri.r.Host != "" {
			names = append(names, "Host")
		}
		sort.Strings(names)
	}
	var out []pair
	seen := map[string]bool{}
	for _, name := range names {
		canon := http.CanonicalHeaderKey(name)
		if strings.Contains(name, "_") || seen[canon] {
			continue
		}
		seen[canon] = true
		var value string
		switch canon {
		case "Host":
			value = ri.r.Host
		case "Transfer-Encoding":
			value = strings.Join(ri.r.TransferEncoding, ",")
		default:
			vals, ok := ri.r.Header[canon]
			if !ok {
				continue
			}
			value = strings.Join(vals, ",")
			if (canon == "Content-Type" || canon == "Content-Length") && len(vals) > 0 {
				value = vals[len(vals)-1] // CONTENT_TYPE is overwritten, not joined
			}
		}
		if (canon == "Content-Type" || canon == "Content-Length") && value == "" {
			continue
		}
		out = append(out, pair{pyTitle(canon), latin1(value)})
	}
	return out
}

// orderedHeaders is get_headers(): the request headers, without the proxy
// ones unless ?show_env is present.
func (ri *reqInfo) orderedHeaders() []pair {
	pairs := ri.headerPairs()
	if ri.args.Has("show_env") {
		return pairs
	}
	hidden := setOf(envHeaders...)
	out := pairs[:0:0]
	for _, p := range pairs {
		if !hidden[p.Key] {
			out = append(out, p)
		}
	}
	return out
}

func (ri *reqInfo) headers() map[string]string {
	out := map[string]string{}
	for _, p := range ri.orderedHeaders() {
		out[p.Key] = p.Value
	}
	return out
}

// isSecure reports whether the original request was HTTPS, trusting the
// X-Forwarded-* headers of a TLS-terminating proxy.
func (ri *reqInfo) forwardedProto() string {
	proto, _ := ri.header("X-Forwarded-Proto")
	if proto == "" {
		proto, _ = ri.header("X-Forwarded-Protocol")
	}
	if proto == "" {
		if v, _ := ri.header("X-Forwarded-Ssl"); v == "on" {
			proto = "https"
		}
	}
	return proto
}

func (ri *reqInfo) scheme() string {
	if ri.r.TLS != nil {
		return "https"
	}
	return "http"
}

func (ri *reqInfo) secureCookie() bool {
	proto := ri.forwardedProto()
	if proto == "" {
		proto = ri.scheme()
	}
	return proto == "https"
}

func hexByte(c byte) string {
	const digits = "0123456789abcdef"
	return string([]byte{digits[c>>4], digits[c&15]})
}

// url is get_url(): Werkzeug's request.url (get_current_url, which quotes
// the path and query and then runs uri_to_iri), with the scheme a proxy
// reports.
func (ri *reqInfo) url() string {
	scheme := ri.forwardedProto()
	if scheme == "" {
		scheme = ri.scheme()
	}
	// PATH_INFO goes through Werkzeug's latin-1/UTF-8 dance (errors replaced).
	path := toValidUTF8(ri.r.URL.Path)
	u := scheme + "://" + ri.r.Host + "/" + uriQuote(strings.TrimLeft(path, "/"), "!$&'()*+,/:;=@%")
	if ri.r.URL.RawQuery != "" {
		u += "?" + uriQuote(ri.r.URL.RawQuery, "!$&'()*+,/:;=?@%")
	}
	return uriToIRI(u)
}

var (
	keepQuery = keptEscapes("&=+#")
	keepPath  = keptEscapes("/?#")
	keepFrag  = keptEscapes("")
)

// keptEscapes lists, as a set of upper-case hex pairs, the escapes
// uri_to_iri does not decode: controls, space, %, DEL and the extra chars.
func keptEscapes(extra string) map[string]bool {
	m := map[string]bool{}
	for c := 0; c <= 0x20; c++ {
		m[strings.ToUpper(hexByte(byte(c)))] = true
	}
	m["25"], m["7F"] = true, true
	for i := 0; i < len(extra); i++ {
		m[strings.ToUpper(hexByte(extra[i]))] = true
	}
	return m
}

// unquotePartial is Werkzeug's _unquote_partial: it decodes %XX escapes
// as UTF-8, except the kept ones; bytes that are not valid UTF-8 stay
// percent-encoded (upper case), as the "werkzeug.url_quote" handler does.
func unquotePartial(s string, keep map[string]bool) string {
	var out strings.Builder
	var run []byte
	flushRun := func() {
		for len(run) > 0 {
			r, size := utf8.DecodeRune(run)
			if r == utf8.RuneError && size <= 1 {
				out.WriteString("%" + strings.ToUpper(hexByte(run[0])))
				run = run[1:]
				continue
			}
			out.Write(run[:size])
			run = run[size:]
		}
	}
	for i := 0; i < len(s); i++ {
		if s[i] == '%' && i+2 < len(s) && isHex(s[i+1]) && isHex(s[i+2]) {
			pairHex := strings.ToUpper(s[i+1 : i+3])
			if !keep[pairHex] {
				run = append(run, unhex(s[i+1])<<4|unhex(s[i+2]))
				i += 2
				continue
			}
			flushRun()
			out.WriteString(s[i : i+3])
			i += 2
			continue
		}
		flushRun()
		out.WriteByte(s[i])
	}
	flushRun()
	return out.String()
}

// uriToIRI is Werkzeug's uri_to_iri for the URLs built here: the host is
// lower-cased (no IDNA decoding), the port normalised, and path, query and
// fragment decoded by unquotePartial.
func uriToIRI(uri string) string {
	parts, err := urlsplit(uri)
	if err != nil {
		return uri
	}
	netloc := ""
	if h := parts.hostname(); h != "" {
		netloc = h
		if strings.Contains(netloc, ":") {
			netloc = "[" + netloc + "]"
		}
	}
	hostinfo := afterLast(parts.netloc, "@")
	if i := strings.LastIndex(hostinfo, "]"); i >= 0 {
		hostinfo = hostinfo[i+1:]
	}
	if _, port, ok := strings.Cut(hostinfo, ":"); ok && allDigits(port) {
		n, _ := strconv.Atoi(port)
		netloc += ":" + strconv.Itoa(n)
	}
	out := parts.scheme + "://" + netloc + unquotePartial(parts.path, keepPath)
	if parts.query != "" {
		out += "?" + unquotePartial(parts.query, keepQuery)
	}
	if parts.fragment != "" {
		out += "#" + unquotePartial(parts.fragment, keepFrag)
	}
	return out
}

// jsonSafe returns text as is when it is UTF-8, and a base64 data URL
// otherwise.
func jsonSafe(b []byte, contentType string) string {
	if utf8.Valid(b) {
		return string(b)
	}
	return "data:" + contentType + ";base64," + base64.StdEncoding.EncodeToString(b)
}

func (ri *reqInfo) filesDict() map[string]any {
	out := map[string]any{}
	for _, f := range ri.files {
		ct := f.ContentType
		if ct == "" {
			ct = "application/octet-stream"
		}
		val := jsonSafe(f.Content, ct)
		switch cur := out[f.Name].(type) {
		case nil:
			out[f.Name] = val
		case string:
			if cur == "" {
				out[f.Name] = val
			} else {
				out[f.Name] = []string{cur, val}
			}
		case []string:
			out[f.Name] = append(cur, val)
		}
	}
	return out
}

func (ri *reqInfo) jsonBody() any {
	var v any
	if !utf8.Valid(ri.data) {
		return nil
	}
	if err := json.Unmarshal(ri.data, &v); err != nil {
		return nil
	}
	return v
}

// dict is get_dict(): the named parts of the request.
func (ri *reqInfo) dict(keys ...string) map[string]any {
	out := map[string]any{}
	for _, k := range keys {
		switch k {
		case "url":
			out[k] = ri.url()
		case "args":
			out[k] = ri.args.Semiflatten()
		case "form":
			out[k] = ri.form.Semiflatten()
		case "data":
			out[k] = jsonSafe(ri.data, "application/octet-stream")
		case "origin":
			out[k] = ri.origin()
		case "headers":
			out[k] = ri.headers()
		case "files":
			out[k] = ri.filesDict()
		case "json":
			out[k] = ri.jsonBody()
		case "method":
			out[k] = ri.r.Method
		}
	}
	return out
}

// cookies parses the Cookie header leniently, as Werkzeug does: the first
// value of each name wins, and quoted values are unquoted.
func (ri *reqInfo) cookies() multiDict {
	var out multiDict
	for _, line := range ri.r.Header.Values("Cookie") {
		for _, part := range strings.Split(line, ";") {
			k, v, _ := strings.Cut(part, "=")
			k = strings.TrimSpace(k)
			v = strings.TrimSpace(v)
			if k == "" {
				continue
			}
			if len(v) >= 2 && v[0] == '"' && v[len(v)-1] == '"' {
				v = unquoteCookie(v[1 : len(v)-1])
			}
			out = append(out, pair{k, v})
		}
	}
	return out
}

// unquoteCookie undoes \" \\ and \ooo octal escapes.
func unquoteCookie(s string) string {
	var b []byte
	for i := 0; i < len(s); i++ {
		if s[i] == '\\' && i+3 < len(s) && isOctal(s[i+1]) && isOctal(s[i+2]) && isOctal(s[i+3]) {
			b = append(b, (s[i+1]-'0')<<6|(s[i+2]-'0')<<3|(s[i+3]-'0'))
			i += 3
		} else if s[i] == '\\' && i+1 < len(s) {
			b = append(b, s[i+1])
			i++
		} else {
			b = append(b, s[i])
		}
	}
	return toValidUTF8(string(b))
}

func isOctal(c byte) bool { return '0' <= c && c <= '7' }

// headerValue is request.headers.get(name) with "" for a missing header.
func (ri *reqInfo) headerValue(name string) string {
	v, _ := ri.header(name)
	return v
}
