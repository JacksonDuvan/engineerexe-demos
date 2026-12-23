package main

import (
	"crypto/md5"
	"crypto/rand"
	"crypto/sha256"
	"crypto/sha512"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"
)

// authorization is a parsed Authorization header, like Werkzeug's.
type authorization struct {
	scheme string
	params map[string]string // a parameter without "=" maps to ""
	token  string
}

func (a *authorization) has(key string) bool {
	_, ok := a.params[key]
	return ok
}

// parseAuthorizationValue is Werkzeug's Authorization.from_header.
func parseAuthorizationValue(value string) *authorization {
	if value == "" {
		return nil
	}
	scheme, rest, _ := strings.Cut(value, " ")
	scheme = strings.ToLower(scheme)
	rest = strings.Trim(rest, " \t")
	if scheme == "basic" {
		raw, err := base64.StdEncoding.Strict().DecodeString(rest)
		if err != nil || !utf8.Valid(raw) {
			return nil
		}
		user, pass, _ := strings.Cut(string(raw), ":")
		return &authorization{scheme: scheme, params: map[string]string{"username": user, "password": pass}}
	}
	if strings.Contains(strings.TrimRight(rest, "="), "=") {
		return &authorization{scheme: scheme, params: parseDictHeader(rest)}
	}
	return &authorization{scheme: scheme, params: map[string]string{}, token: rest}
}

// parseListHeader is Werkzeug's parse_list_header: comma-separated items,
// commas inside quoted strings kept.
func parseListHeader(value string) []string {
	var items []string
	var item strings.Builder
	escape, quote := false, false
	for _, c := range value {
		switch {
		case escape:
			escape = false
			item.WriteRune(c)
			continue
		case quote:
			if c == '\\' {
				escape = true
			} else if c == '"' {
				quote = false
			}
			item.WriteRune(c)
			continue
		}
		if c == ',' {
			items = append(items, item.String())
			item.Reset()
			continue
		}
		if c == '"' {
			quote = true
		}
		item.WriteRune(c)
	}
	if quote {
		return nil
	}
	items = append(items, item.String())
	var out []string
	for _, it := range items {
		if it = strings.Trim(it, " \t"); it != "" {
			out = append(out, unquoteHeaderValue(it))
		}
	}
	return out
}

func unquoteHeaderValue(value string) string {
	if len(value) >= 2 && value[0] == '"' && value[len(value)-1] == '"' {
		inner := value[1 : len(value)-1]
		var b strings.Builder
		for i := 0; i < len(inner); i++ {
			if inner[i] == '\\' && i+1 < len(inner) {
				i++
			}
			b.WriteByte(inner[i])
		}
		return b.String()
	}
	return value
}

// parseDictHeader is Werkzeug's parse_dict_header (without RFC 2231
// key*= handling).
func parseDictHeader(value string) map[string]string {
	out := map[string]string{}
	for _, item := range parseListHeader(value) {
		key, val, hasValue := strings.Cut(item, "=")
		key = strings.Trim(key, " \t")
		if key == "" {
			continue
		}
		if !hasValue {
			out[key] = ""
			continue
		}
		out[key] = unquoteHeaderValue(strings.Trim(val, " \t"))
	}
	return out
}

// parseDigestAuthorization treats Digest credentials that miss a required
// parameter as absent, as Werkzeug 0.14 did.
func parseDigestAuthorization(value string) *authorization {
	auth := parseAuthorizationValue(value)
	if auth == nil || auth.scheme != "digest" {
		return auth
	}
	for _, key := range []string{"username", "realm", "nonce", "uri", "response"} {
		if !auth.has(key) {
			return nil
		}
	}
	if auth.has("qop") && (auth.params["nc"] == "" || auth.params["cnonce"] == "") {
		return nil
	}
	return auth
}

func checkBasicAuth(ri *reqInfo, user, passwd string) bool {
	auth := parseAuthorizationValue(ri.headerValue("Authorization"))
	return auth != nil && auth.scheme == "basic" &&
		auth.params["username"] == user && auth.params["password"] == passwd
}

// digestHash is H() of the digest scheme: MD5 unless SHA-256 or SHA-512.
func digestHash(data []byte, algorithm string) string {
	switch algorithm {
	case "SHA-256":
		sum := sha256.Sum256(data)
		return hex.EncodeToString(sum[:])
	case "SHA-512":
		sum := sha512.Sum512(data)
		return hex.EncodeToString(sum[:])
	default:
		sum := md5.Sum(data)
		return hex.EncodeToString(sum[:])
	}
}

func joinColon(parts ...string) []byte { return []byte(strings.Join(parts, ":")) }

var errDigest = errors.New("digest: wrong qop or missing parameter")

// digestResponse computes the expected response hash of the credentials.
func digestResponse(c *authorization, password, method, uri string, body []byte) (string, error) {
	algorithm := c.params["algorithm"]
	ha1 := digestHash(joinColon(c.params["username"], c.params["realm"], password), algorithm)
	qop, hasQop := c.params["qop"]
	var ha2 string
	switch {
	case !hasQop || qop == "auth":
		ha2 = digestHash(joinColon(method, uri), algorithm)
	case qop == "auth-int":
		ha2 = digestHash(joinColon(method, uri, digestHash(body, algorithm)), algorithm)
	default:
		return "", errDigest
	}
	if !hasQop {
		return digestHash(joinColon(ha1, c.params["nonce"], ha2), algorithm), nil
	}
	for _, k := range []string{"nonce", "nc", "cnonce", "qop"} {
		if !c.has(k) {
			return "", errDigest
		}
	}
	return digestHash(joinColon(ha1, c.params["nonce"], c.params["nc"], c.params["cnonce"], qop, ha2), algorithm), nil
}

func checkDigestAuth(ri *reqInfo, user, passwd string) (bool, error) {
	value := ri.headerValue("Authorization")
	if value == "" {
		return false, nil
	}
	c := parseDigestAuthorization(value)
	if c == nil || c.params["username"] != user {
		return false, nil
	}
	uri := ri.r.URL.Path
	if ri.r.URL.RawQuery != "" {
		uri += "?" + ri.r.URL.RawQuery
	}
	expected, err := digestResponse(c, passwd, ri.r.Method, uri, ri.data)
	if err != nil {
		return false, err
	}
	return c.params["response"] == expected, nil
}

// quoteHeaderValue is Werkzeug's quote_header_value.
func quoteHeaderValue(value string, allowToken bool) string {
	if value == "" {
		return `""`
	}
	if allowToken && allTokenChars(value) {
		return value
	}
	value = strings.ReplaceAll(strings.ReplaceAll(value, `\`, `\\`), `"`, `\"`)
	return `"` + value + `"`
}

// digestChallenge is a 401 with a Digest WWW-Authenticate challenge. qop is
// nil for "auth, auth-int" and "" for an RFC 2069 challenge without qop.
func digestChallenge(ri *reqInfo, qop *string, algorithm string, stale bool) *response {
	resp := textResponse(401, htmlType, "")
	random := make([]byte, 20)
	rand.Read(random)
	nonce := digestHash(append([]byte(ri.remoteAddr()+":"+strconv.FormatFloat(float64(time.Now().UnixNano())/1e9, 'f', -1, 64)+":"), random[:10]...), algorithm)
	opaque := digestHash(random[10:], algorithm)
	staleText := "FALSE"
	if stale {
		staleText = "TRUE"
	}
	items := []string{
		"realm=" + quoteHeaderValue("me@kennethreitz.com", false),
		"nonce=" + quoteHeaderValue(nonce, false),
	}
	if qop == nil {
		items = append(items, "qop="+quoteHeaderValue("auth, auth-int", false))
	} else if *qop != "" {
		items = append(items, "qop="+quoteHeaderValue(*qop, false))
	}
	items = append(items,
		"opaque="+quoteHeaderValue(opaque, false),
		"algorithm="+quoteHeaderValue(algorithm, true),
		"stale="+quoteHeaderValue(staleText, true),
	)
	resp.header.Set("WWW-Authenticate", "Digest "+strings.Join(items, ", "))
	return resp
}
