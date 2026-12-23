package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net/http"
	"strconv"
	"strings"
	"time"
	"unicode/utf16"
)

const htmlType = "text/html; charset=utf-8"

// response is a buffered answer, built by a handler and possibly changed by
// a wrapper (fixed-content status, compression) before it is sent.
type response struct {
	status int
	header http.Header
	body   []byte
	raw    func(w http.ResponseWriter) // writes the whole answer itself
}

func newResponse(status int, contentType string, body []byte) *response {
	h := http.Header{}
	if contentType != "" {
		h.Set("Content-Type", contentType)
	}
	return &response{status: status, header: h, body: body}
}

func textResponse(status int, contentType, body string) *response {
	return newResponse(status, contentType, []byte(body))
}

// send writes the response with a Content-Length, as Werkzeug does for a
// buffered body.
func (resp *response) send(w http.ResponseWriter) {
	if resp.raw != nil {
		resp.raw(w)
		return
	}
	if resp.status < 200 {
		sendInformational(w, resp)
		return
	}
	h := w.Header()
	for k, v := range resp.header {
		h[k] = v
	}
	if _, ok := h["Content-Type"]; !ok {
		// Never let net/http sniff a type.
		h["Content-Type"] = nil
	}
	if bodyAllowed(resp.status) {
		h.Set("Content-Length", strconv.Itoa(len(resp.body)))
	} else {
		h.Del("Content-Length")
	}
	w.WriteHeader(resp.status)
	if bodyAllowed(resp.status) {
		w.Write(resp.body)
	}
}

func bodyAllowed(status int) bool {
	return status >= 200 && status != 204 && status != 304
}

// marshalJSON encodes v as Flask does: sorted keys, two-space indent, ASCII
// only, and a trailing newline.
func marshalJSON(v any, indent bool) []byte {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	if indent {
		enc.SetIndent("", "  ")
	}
	if err := enc.Encode(v); err != nil {
		return []byte("null\n")
	}
	return asciiJSON(buf.Bytes())
}

// asciiJSON escapes every non-ASCII character as \uXXXX, like Python's
// json.dumps with ensure_ascii.
func asciiJSON(b []byte) []byte {
	ascii := true
	for _, c := range b {
		if c >= 0x80 {
			ascii = false
			break
		}
	}
	if ascii {
		return b
	}
	var out bytes.Buffer
	for _, r := range string(b) {
		switch {
		case r < 0x80:
			out.WriteByte(byte(r))
		case r > 0xFFFF:
			r1, r2 := utf16.EncodeRune(r)
			fmt.Fprintf(&out, "\\u%04x\\u%04x", r1, r2)
		default:
			fmt.Fprintf(&out, "\\u%04x", r)
		}
	}
	return out.Bytes()
}

func jsonResponse(status int, v any) *response {
	return newResponse(status, "application/json", marshalJSON(v, true))
}

// statusPhrases are Werkzeug's reason phrases.
var werkzeugPhrases = map[int]string{
	100: "Continue", 101: "Switching Protocols", 102: "Processing", 103: "Early Hints",
	200: "OK", 201: "Created", 202: "Accepted", 203: "Non Authoritative Information",
	204: "No Content", 205: "Reset Content", 206: "Partial Content", 207: "Multi Status",
	208: "Already Reported", 226: "IM Used",
	300: "Multiple Choices", 301: "Moved Permanently", 302: "Found", 303: "See Other",
	304: "Not Modified", 305: "Use Proxy", 306: "Switch Proxy", 307: "Temporary Redirect",
	308: "Permanent Redirect",
	400: "Bad Request", 401: "Unauthorized", 402: "Payment Required", 403: "Forbidden",
	404: "Not Found", 405: "Method Not Allowed", 406: "Not Acceptable",
	407: "Proxy Authentication Required", 408: "Request Timeout", 409: "Conflict",
	410: "Gone", 411: "Length Required", 412: "Precondition Failed",
	413: "Request Entity Too Large", 414: "Request URI Too Long",
	415: "Unsupported Media Type", 416: "Requested Range Not Satisfiable",
	417: "Expectation Failed", 418: "I'm a teapot", 421: "Misdirected Request",
	422: "Unprocessable Entity", 423: "Locked", 424: "Failed Dependency", 425: "Too Early",
	426: "Upgrade Required", 428: "Precondition Required", 429: "Too Many Requests",
	431: "Request Header Fields Too Large", 449: "Retry With",
	451: "Unavailable For Legal Reasons",
	500: "Internal Server Error", 501: "Not Implemented", 502: "Bad Gateway",
	503: "Service Unavailable", 504: "Gateway Timeout", 505: "HTTP Version Not Supported",
	506: "Variant Also Negotiates", 507: "Insufficient Storage", 508: "Loop Detected",
	510: "Not Extended", 511: "Network Authentication Failed",
}

// statusPhrases are the phrases httpbin.org sends: Werkzeug's, with three
// changed and two removed.
var statusPhrases = func() map[int]string {
	m := map[int]string{}
	for k, v := range werkzeugPhrases {
		m[k] = v
	}
	m[203] = "Non-Authoritative Information"
	m[207] = "Multi-Status"
	m[511] = "Network Authentication Required"
	delete(m, 306)
	delete(m, 449)
	return m
}()

// errorResponse is a JSON error in httpbin.org's format.
func errorResponse(status int, detail string) *response {
	body, _ := json.MarshalIndent(orderedError{status, werkzeugPhrases[status], detail}, "", "  ")
	return newResponse(status, "application/json", append(asciiJSON(body), '\n'))
}

// orderedError keeps json.dumps' insertion order of the error fields.
type orderedError struct {
	StatusCode int    `json:"status_code"`
	Error      string `json:"error"`
	Detail     string `json:"detail"`
}

// werkzeugErrorPage is the HTML body of an HTTP exception such as 404.
func werkzeugErrorPage(status int, description string) *response {
	name := werkzeugPhrases[status]
	body := fmt.Sprintf("<!doctype html>\n<html lang=en>\n<title>%d %s</title>\n<h1>%s</h1>\n<p>%s</p>\n",
		status, name, name, description)
	return textResponse(status, htmlType, body)
}

func notFound() *response {
	return werkzeugErrorPage(404, "The requested URL was not found on the server. If you entered the URL manually please check your spelling and try again.")
}

func internalError() *response {
	return werkzeugErrorPage(500, "The server encountered an internal error and was unable to complete your request. Either the server is overloaded or there is an error in the application.")
}

// redirectResponse is Flask's redirect(): a 302 with a small HTML body.
func redirectResponse(location string) *response {
	esc := escapeHTML(location)
	body := "<!doctype html>\n<html lang=en>\n<title>Redirecting...</title>\n<h1>Redirecting...</h1>\n" +
		"<p>You should be redirected automatically to the target URL: <a href=\"" + esc + "\">" + esc +
		"</a>. If not, click the link.\n"
	resp := textResponse(302, htmlType, body)
	resp.header.Set("Location", location)
	return resp
}

func httpDate(t time.Time) string {
	return t.UTC().Format(http.TimeFormat)
}

// cookieOptions are the attributes of a Set-Cookie value.
type cookieOptions struct {
	Domain   string
	Path     string // "" leaves Path out
	Secure   bool
	HttpOnly bool
	SameSite string
	Delete   bool
}

func cookieValueNeedsNoQuote(c byte) bool {
	return ('a' <= c && c <= 'z') || ('A' <= c && c <= 'Z') || ('0' <= c && c <= '9') ||
		strings.IndexByte("_!#$%&'()*+-./:<=>?@[]^`{|}~", c) >= 0
}

// quoteCookieValue quotes a value with characters RFC 6265 does not allow,
// with \ooo escapes, as Werkzeug's dump_cookie does.
func quoteCookieValue(v string) string {
	plain := true
	for i := 0; i < len(v); i++ {
		if !cookieValueNeedsNoQuote(v[i]) {
			plain = false
			break
		}
	}
	if plain {
		return v
	}
	var b strings.Builder
	b.WriteByte('"')
	for i := 0; i < len(v); i++ {
		c := v[i]
		switch {
		case c == '"' || c == '\\':
			b.WriteByte('\\')
			b.WriteByte(c)
		case c < 0x20 || c == ',' || c == ';' || c >= 0x7f:
			fmt.Fprintf(&b, "\\%03o", c)
		default:
			b.WriteByte(c)
		}
	}
	b.WriteByte('"')
	return b.String()
}

// dumpCookie formats a Set-Cookie value like Werkzeug's dump_cookie.
func dumpCookie(name, value string, o cookieOptions) string {
	parts := []string{name + "=" + quoteCookieValue(value)}
	if o.Domain != "" {
		d, _, _ := strings.Cut(o.Domain, ":")
		parts = append(parts, "Domain="+strings.TrimLeft(d, "."))
	}
	if o.Delete {
		parts = append(parts, "Expires=Thu, 01 Jan 1970 00:00:00 GMT", "Max-Age=0")
	}
	if o.Secure {
		parts = append(parts, "Secure")
	}
	if o.HttpOnly {
		parts = append(parts, "HttpOnly")
	}
	if o.Path != "" {
		parts = append(parts, "Path="+uriQuote(o.Path, "%!$&'()*+,/:=@"))
	}
	if o.SameSite != "" {
		parts = append(parts, "SameSite="+o.SameSite)
	}
	return strings.Join(parts, "; ")
}

func (resp *response) setCookie(name, value string, o cookieOptions) {
	resp.header.Add("Set-Cookie", dumpCookie(name, value, o))
}

func escapeHTML(s string) string {
	r := strings.NewReplacer("&", "&amp;", "'", "&#39;", "<", "&lt;", ">", "&gt;", "\"", "&#34;")
	return r.Replace(s)
}
