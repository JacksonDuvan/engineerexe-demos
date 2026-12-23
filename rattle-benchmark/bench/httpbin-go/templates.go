package main

import (
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"strings"
)

// The templates and static files are read from httpbin's Python package
// (../httpbin-py/httpbin next to this module, or $HTTPBIN_ASSETS). The few
// Jinja constructs they use are rendered here: include, a flag test, and
// url_for() calls.

func assetsDir() string {
	if dir := os.Getenv("HTTPBIN_ASSETS"); dir != "" {
		return dir
	}
	candidates := []string{"../httpbin-py/httpbin"}
	if exe, err := os.Executable(); err == nil {
		candidates = append([]string{filepath.Join(filepath.Dir(exe), "../httpbin-py/httpbin")}, candidates...)
	}
	for _, c := range candidates {
		if _, err := os.Stat(filepath.Join(c, "templates")); err == nil {
			return c
		}
	}
	return candidates[len(candidates)-1]
}

// endpoints maps Flask endpoint names to their URL rules, for url_for().
var endpoints = map[string]string{
	"view_landing_page":            "/legacy",
	"view_origin":                  "/ip",
	"view_uuid":                    "/uuid",
	"view_user_agent":              "/user-agent",
	"view_headers":                 "/headers",
	"view_get":                     "/get",
	"view_post":                    "/post",
	"view_anything":                "/anything",
	"decode_base64":                "/base64/<value>",
	"encoding":                     "/encoding/utf8",
	"view_gzip_encoded_content":    "/gzip",
	"view_deflate_encoded_content": "/deflate",
	"view_brotli_encoded_content":  "/brotli",
	"view_status_code":             "/status/<codes>",
	"response_headers":             "/response-headers",
	"redirect_n_times":             "/redirect/<n>",
	"redirect_to":                  "/redirect-to",
	"relative_redirect_n_times":    "/relative-redirect/<n>",
	"absolute_redirect_n_times":    "/absolute-redirect/<n>",
	"view_cookies":                 "/cookies",
	"set_cookies":                  "/cookies/set",
	"delete_cookies":               "/cookies/delete",
	"basic_auth":                   "/basic-auth/<user>/<passwd>",
	"hidden_basic_auth":            "/hidden-basic-auth/<user>/<passwd>",
	"digest_auth":                  "/digest-auth/<qop>/<user>/<passwd>/<algorithm>/<stale_after>",
	"stream_n_messages":            "/stream/<n>",
	"delay_response":               "/delay/<delay>",
	"drip":                         "/drip",
	"range_request":                "/range/<numbytes>",
	"view_html_page":               "/html",
	"view_robots_page":             "/robots.txt",
	"view_deny_page":               "/deny",
	"cache":                        "/cache",
	"etag":                         "/etag/<etag>",
	"cache_control":                "/cache/<value>",
	"random_bytes":                 "/bytes/<n>",
	"stream_random_bytes":          "/stream-bytes/<n>",
	"links":                        "/links/<n>",
	"image":                        "/image",
	"image_png":                    "/image/png",
	"image_jpeg":                   "/image/jpeg",
	"image_webp":                   "/image/webp",
	"image_svg":                    "/image/svg",
	"view_forms_post":              "/forms/post",
	"xml":                          "/xml",
	"static":                       "/static/<filename>",
	"flasgger.static":              "/flasgger_static/<filename>",
}

var (
	urlForCall = regexp.MustCompile(`^url_for\(\s*'([^']+)'\s*(?:,(.*))?\)$`)
	kwargRe    = regexp.MustCompile(`(\w+)\s*=\s*('[^']*'|\d+)`)
	dictItemRe = regexp.MustCompile(`'([^']*)'\s*:\s*'([^']*)'`)
	exprRe     = regexp.MustCompile(`\{\{(.*?)\}\}`)
	includeRe  = regexp.MustCompile(`\{%\s*include\s+'([^']+)'\s*%\}`)
	ifBlockRe  = regexp.MustCompile(`(?s)\{%\s*if\s+([\w.]+)\s*%\}(.*?)\{%\s*endif\s*%\}`)
)

// urlFor builds a URL for a url_for() call as Werkzeug does: rule arguments
// fill the path, the others become the query string.
func urlFor(expr string) (string, bool) {
	m := urlForCall.FindStringSubmatch(strings.TrimSpace(expr))
	if m == nil {
		return "", false
	}
	rule, ok := endpoints[m[1]]
	if !ok {
		return "", false
	}
	var args []pair
	if strings.Contains(m[2], "**{") {
		for _, d := range dictItemRe.FindAllStringSubmatch(m[2], -1) {
			args = append(args, pair{d[1], d[2]})
		}
	} else {
		for _, kw := range kwargRe.FindAllStringSubmatch(m[2], -1) {
			args = append(args, pair{kw[1], strings.Trim(kw[2], "'")})
		}
	}
	var query []string
	for _, a := range args {
		placeholder := "<" + a.Key + ">"
		if strings.Contains(rule, placeholder) {
			rule = strings.Replace(rule, placeholder, uriQuote(a.Value, "!$&'()*+,/:;=@"), 1)
		} else {
			query = append(query, formQuote(a.Key)+"="+formQuote(a.Value))
		}
	}
	// Optional trailing segments of the digest route that were not given.
	if strings.Contains(rule, "<") {
		return "", false
	}
	if len(query) > 0 {
		rule += "?" + strings.Join(query, "&")
	}
	return rule, true
}

// formQuote is urlencode's quote_plus with Werkzeug's extra safe characters.
func formQuote(s string) string {
	q := url.QueryEscape(s)
	for _, c := range "!$'()*,/:;?@" {
		q = strings.ReplaceAll(q, fmt.Sprintf("%%%02X", c), string(c))
	}
	return q
}

// templateContext holds the values of the non-url_for expressions.
var templateContext = map[string]string{
	"title":                    "httpbin.org",
	"specs[0]['url']":          "/spec.json",
	"tracking_enabled":         "",
	"config.JWT_AUTH_URL_RULE": "",
}

func trackingEnabled() bool {
	_, ok := os.LookupEnv("HTTPBIN_TRACKING")
	return ok
}

// renderTemplate renders one of httpbin's templates.
func renderTemplate(name string) ([]byte, error) {
	raw, err := os.ReadFile(filepath.Join(assetsDir(), "templates", name))
	if err != nil {
		return nil, err
	}
	// Jinja drops a single trailing newline of each template.
	src := strings.TrimSuffix(string(raw), "\n")
	src = ifBlockRe.ReplaceAllStringFunc(src, func(block string) string {
		m := ifBlockRe.FindStringSubmatch(block)
		if m[1] == "tracking_enabled" && trackingEnabled() {
			return m[2]
		}
		return ""
	})
	var renderErr error
	src = includeRe.ReplaceAllStringFunc(src, func(inc string) string {
		included, err := renderTemplate(includeRe.FindStringSubmatch(inc)[1])
		if err != nil {
			renderErr = err
		}
		return string(included)
	})
	if renderErr != nil {
		return nil, renderErr
	}
	autoescape := strings.HasSuffix(name, ".html") || strings.HasSuffix(name, ".xml")
	src = exprRe.ReplaceAllStringFunc(src, func(e string) string {
		expr := strings.TrimSpace(exprRe.FindStringSubmatch(e)[1])
		value, ok := urlFor(expr)
		if !ok {
			value = templateContext[expr]
		}
		if autoescape {
			value = escapeHTML(value)
		}
		return value
	})
	return []byte(src), nil
}
