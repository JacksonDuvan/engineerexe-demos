package main

import (
	"bytes"
	"compress/gzip"
	"compress/zlib"
	"crypto/rand"
	_ "embed"
	"encoding/base64"
	"fmt"
	"hash/adler32"
	"io/fs"
	"math"
	"math/big"
	mathrand "math/rand/v2"
	"net/http"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/andybalholm/brotli"
	"github.com/klauspost/compress/zstd"
)

//go:embed spec.json
var specJSON []byte

var (
	authMethods     = []string{"GET", "POST", "PUT", "DELETE", "PATCH", "TRACE"}
	bodyEchoMethods = []string{"GET", "POST", "PUT", "DELETE", "PATCH", "TRACE", "QUERY"}
	allowedRedirect = parseAllowedDomains(os.Getenv("ALLOWED_REDIRECT_DOMAINS"))
)

// view is a handler that builds a buffered response.
type view func(ri *reqInfo) *response

// streamView is a handler that writes its own (streamed) response.
type streamView func(w http.ResponseWriter, ri *reqInfo)

func handle(mux *http.ServeMux, methods []string, path string, v view) {
	handleStream(mux, methods, path, func(w http.ResponseWriter, ri *reqInfo) { v(ri).send(w) })
}

func handleStream(mux *http.ServeMux, methods []string, path string, v streamView) {
	h := func(w http.ResponseWriter, r *http.Request) {
		ri := info(r)
		ri.r = r // the request ServeMux matched, which carries the path values
		v(w, ri)
	}
	for _, m := range methods {
		mux.HandleFunc(m+" "+path, h)
	}
}

var get = []string{"GET"}

func registerRoutes(mux *http.ServeMux) {
	handle(mux, get, "/{$}", templateView("flasgger/index.html", htmlType))
	handle(mux, get, "/legacy", templateView("index.html", htmlType))
	handle(mux, get, "/spec.json", func(ri *reqInfo) *response {
		return newResponse(200, "application/json", specJSON)
	})
	handleStream(mux, get, "/flasgger_static/{file...}", staticFiles("static/swagger-ui"))
	handleStream(mux, get, "/static/{file...}", staticFiles("static"))

	handle(mux, get, "/html", fixedContentStatus(templateView("moby.html", htmlType)))
	handle(mux, get, "/robots.txt", fixedContentStatus(func(ri *reqInfo) *response {
		return textResponse(200, "text/plain", robotsTxt)
	}))
	handle(mux, get, "/deny", fixedContentStatus(func(ri *reqInfo) *response {
		return textResponse(200, "text/plain", angryASCII)
	}))
	handle(mux, get, "/encoding/utf8", fixedContentStatus(templateView("UTF-8-demo.txt", htmlType)))
	handle(mux, get, "/xml", fixedContentStatus(templateView("sample.xml", "application/xml")))
	handle(mux, get, "/json", fixedContentStatus(viewJSON))
	handle(mux, get, "/image", fixedContentStatus(viewImage))
	handle(mux, get, "/image/png", fixedContentStatus(imagePNG))
	handle(mux, get, "/image/jpeg", fixedContentStatus(imageJPEG))
	handle(mux, get, "/image/webp", fixedContentStatus(imageWEBP))
	handle(mux, get, "/image/svg", fixedContentStatus(imageSVG))
	handle(mux, get, "/forms/post", templateView("forms-post.html", htmlType))

	handle(mux, get, "/ip", func(ri *reqInfo) *response {
		return jsonResponse(200, map[string]any{"origin": ri.origin()})
	})
	handle(mux, get, "/uuid", func(ri *reqInfo) *response {
		return jsonResponse(200, map[string]any{"uuid": uuid4()})
	})
	handle(mux, get, "/headers", func(ri *reqInfo) *response {
		return jsonResponse(200, ri.dict("headers"))
	})
	handle(mux, get, "/user-agent", func(ri *reqInfo) *response {
		var ua any
		for k, v := range ri.headers() {
			if strings.EqualFold(k, "user-agent") {
				ua = v
			}
		}
		return jsonResponse(200, map[string]any{"user-agent": ua})
	})
	handle(mux, get, "/get", viewGet)
	handle(mux, bodyEchoMethods, "/anything", viewAnything)
	handle(mux, bodyEchoMethods, "/anything/{anything...}", func(ri *reqInfo) *response {
		if ri.r.PathValue("anything") == "" {
			return notFound()
		}
		return viewAnything(ri)
	})
	bodyEcho := func(ri *reqInfo) *response {
		return jsonResponse(200, ri.dict("url", "args", "form", "data", "origin", "headers", "files", "json"))
	}
	handle(mux, []string{"POST"}, "/post", bodyEcho)
	handle(mux, []string{"PUT"}, "/put", bodyEcho)
	handle(mux, []string{"PATCH"}, "/patch", bodyEcho)
	handle(mux, []string{"DELETE"}, "/delete", bodyEcho)

	handle(mux, get, "/gzip", encoded("gzipped", "gzip", gzipBytes))
	handle(mux, get, "/deflate", encoded("deflated", "deflate", deflateBytes))
	handle(mux, get, "/brotli", encoded("brotli", "br", brotliBytes))
	handle(mux, get, "/zstd", encoded("zstd", "zstd", zstdBytes))

	handle(mux, get, "/redirect/{n}", intPath("n", redirectNTimes))
	handle(mux, authMethods, "/redirect-to", redirectTo)
	handle(mux, get, "/relative-redirect/{n}", intPath("n", relativeRedirect))
	handle(mux, get, "/absolute-redirect/{n}", intPath("n", absoluteRedirect))
	handleStream(mux, get, "/stream/{n}", streamMessages)

	handle(mux, authMethods, "/status/{codes}", viewStatusCode)
	handle(mux, authMethods, "/status/{codes}/{rest...}", func(ri *reqInfo) *response {
		if ri.r.PathValue("rest") == "" {
			return notFound()
		}
		return viewStatusCode(ri)
	})
	handle(mux, []string{"GET", "POST"}, "/response-headers", responseHeaders)

	handle(mux, get, "/cookies", viewCookies)
	handle(mux, get, "/cookies/set/{name}/{value}", setCookie)
	handle(mux, get, "/cookies/set", setCookies)
	handle(mux, get, "/cookies/delete", deleteCookies)

	handle(mux, authMethods, "/basic-auth/{user}/{passwd}", func(ri *reqInfo) *response {
		return basicAuth(ri, 401)
	})
	handle(mux, authMethods, "/hidden-basic-auth/{user}/{passwd}", func(ri *reqInfo) *response {
		return basicAuth(ri, 404)
	})
	handle(mux, authMethods, "/bearer", bearerAuth)
	handle(mux, authMethods, "/digest-auth/{qop}/{user}/{passwd}", digestAuth)
	handle(mux, authMethods, "/digest-auth/{qop}/{user}/{passwd}/{algorithm}", digestAuth)
	handle(mux, authMethods, "/digest-auth/{qop}/{user}/{passwd}/{algorithm}/{stale_after}", digestAuth)

	handle(mux, bodyEchoMethods, "/delay/{delay}", delayResponse)
	handleStream(mux, get, "/drip", drip)
	handle(mux, get, "/base64/{value}", decodeBase64)
	handle(mux, get, "/cache", cache)
	handle(mux, get, "/etag/{etag}", etag)
	handle(mux, get, "/cache/{value}", intPath("value", func(ri *reqInfo, n int64) *response {
		resp := viewGet(ri)
		resp.header.Set("Cache-Control", fmt.Sprintf("public, max-age=%d", n))
		return resp
	}))
	handle(mux, get, "/bytes/{n}", intPath("n", randomBytes))
	handleStream(mux, get, "/stream-bytes/{n}", streamRandomBytes)
	handleStream(mux, get, "/range/{numbytes}", rangeRequest)
	handle(mux, get, "/links/{n}/{offset}", linkPage)
	handle(mux, get, "/links/{n}", intPath("n", func(ri *reqInfo, n int64) *response {
		return redirectResponse(fmt.Sprintf("/links/%d/0", n))
	}))
}

// routeInt reads an <int:...> path segment: ASCII digits only, saturating
// beyond int64 (Python ints are unbounded).
func routeInt(ri *reqInfo, name string) (int64, bool) {
	s := ri.r.PathValue(name)
	if !allDigits(s) {
		return 0, false
	}
	n, err := strconv.ParseInt(s, 10, 64)
	if err != nil {
		n = math.MaxInt64
	}
	return n, true
}

func intPath(name string, f func(ri *reqInfo, n int64) *response) view {
	return func(ri *reqInfo) *response {
		n, ok := routeInt(ri, name)
		if !ok {
			return notFound()
		}
		return f(ri, n)
	}
}

func templateView(name, contentType string) view {
	return func(ri *reqInfo) *response {
		body, err := renderTemplate(name)
		if err != nil {
			return internalError()
		}
		return newResponse(200, contentType, body)
	}
}

// staticFiles serves a file as Flask's send_from_directory does:
// Content-Disposition inline, Cache-Control no-cache (no max age is
// configured), Werkzeug's "mtime-size-adler32(path)" ETag, Last-Modified,
// and conditional/range handling.
func staticFiles(dir string) streamView {
	return func(w http.ResponseWriter, ri *reqInfo) {
		name := ri.r.PathValue("file")
		base, err := filepath.Abs(filepath.Join(assetsDir(), dir))
		if err != nil || name == "" || strings.HasSuffix(name, "/") || !fs.ValidPath(name) {
			notFound().send(w)
			return
		}
		path := filepath.Join(base, filepath.FromSlash(name))
		f, err := os.Open(path)
		if err != nil {
			notFound().send(w)
			return
		}
		defer f.Close()
		fi, err := f.Stat()
		if err != nil || fi.IsDir() {
			notFound().send(w)
			return
		}
		mtime := float64(fi.ModTime().Unix()) + float64(fi.ModTime().Nanosecond())*1e-9
		mtimeText := strconv.FormatFloat(mtime, 'f', -1, 64)
		if !strings.Contains(mtimeText, ".") {
			mtimeText += ".0"
		}
		h := w.Header()
		h.Set("Content-Type", staticContentType(name))
		h.Set("Content-Disposition", "inline; filename="+quoteHeaderValue(filepath.Base(path), true))
		h.Set("Cache-Control", "no-cache")
		h.Set("ETag", fmt.Sprintf(`"%s-%d-%d"`, mtimeText, fi.Size(), adler32.Checksum([]byte(path))))
		http.ServeContent(w, ri.r, name, fi.ModTime(), f)
	}
}

// staticContentType is Python's mimetypes.guess_type for the files httpbin
// ships, with the charset Werkzeug adds to text types.
func staticContentType(name string) string {
	switch strings.ToLower(filepath.Ext(name)) {
	case ".css":
		return "text/css; charset=utf-8"
	case ".js":
		return "text/javascript; charset=utf-8"
	case ".txt":
		return "text/plain; charset=utf-8"
	case ".html", ".htm":
		return "text/html; charset=utf-8"
	case ".ico":
		return "image/x-icon"
	case ".png":
		return "image/png"
	case ".svg":
		return "image/svg+xml; charset=utf-8"
	case ".json":
		return "application/json"
	}
	return "application/octet-stream"
}

// fixedContentStatus lets a fixed-content view answer with ?status=N.
func fixedContentStatus(v view) view {
	return func(ri *reqInfo) *response {
		status := 0
		if ri.args.Has("status") {
			s, ok := servableStatus(ri.args.Get("status"))
			if !ok {
				return textResponse(400, "text/plain; charset=utf-8", statusRefusal)
			}
			status = s
		}
		resp := v(ri)
		if status != 0 && resp.status == 200 {
			resp.status = status
		}
		return resp
	}
}

func imageView(file, contentType string) view {
	return func(ri *reqInfo) *response {
		data, err := os.ReadFile(filepath.Join(assetsDir(), "templates", "images", file))
		if err != nil {
			return internalError()
		}
		return newResponse(200, contentType, data)
	}
}

var (
	imagePNG  = imageView("pig_icon.png", "image/png")
	imageJPEG = imageView("jackal.jpg", "image/jpeg")
	imageWEBP = imageView("wolf_1.webp", "image/webp")
	imageSVG  = imageView("svg_logo.svg", "image/svg+xml")
)

// viewImage returns an image of the type the Accept header asks for.
func viewImage(ri *reqInfo) *response {
	values, ok := ri.r.Header["Accept"]
	if !ok {
		return imagePNG(ri)
	}
	accept := strings.ToLower(strings.Join(values, ","))
	switch {
	case strings.Contains(accept, "image/webp"):
		return imageWEBP(ri)
	case strings.Contains(accept, "image/svg+xml"):
		return imageSVG(ri)
	case strings.Contains(accept, "image/jpeg"):
		return imageJPEG(ri)
	case strings.Contains(accept, "image/png") || strings.Contains(accept, "image/*") || acceptsAnyType(accept):
		return imagePNG(ri)
	}
	return statusCodeResponse(406)
}

func viewJSON(ri *reqInfo) *response {
	return jsonResponse(200, map[string]any{
		"slideshow": map[string]any{
			"title":  "Sample Slide Show",
			"date":   "date of publication",
			"author": "Yours Truly",
			"slides": []any{
				map[string]any{"type": "all", "title": "Wake up to WonderWidgets!"},
				map[string]any{
					"type":  "all",
					"title": "Overview",
					"items": []string{
						"Why <em>WonderWidgets</em> are great",
						"Who <em>buys</em> WonderWidgets",
					},
				},
			},
		},
	})
}

func viewGet(ri *reqInfo) *response {
	return jsonResponse(200, ri.dict("url", "args", "headers", "origin"))
}

func viewAnything(ri *reqInfo) *response {
	return jsonResponse(200, ri.dict("url", "args", "headers", "origin", "method", "form", "data", "files", "json"))
}

func uuid4() string {
	var b [16]byte
	rand.Read(b[:])
	b[6] = b[6]&0x0f | 0x40
	b[8] = b[8]&0x3f | 0x80
	return fmt.Sprintf("%x-%x-%x-%x-%x", b[0:4], b[4:6], b[6:8], b[8:10], b[10:16])
}

// encoded serves the request echo compressed with the given encoding.
func encoded(flag, contentEncoding string, compress func([]byte) []byte) view {
	return func(ri *reqInfo) *response {
		d := ri.dict("origin", "headers")
		d["method"] = ri.r.Method
		d[flag] = true
		resp := jsonResponse(200, d)
		resp.body = compress(resp.body)
		resp.header.Set("Content-Encoding", contentEncoding)
		return resp
	}
}

// The compressors are pooled: each one allocates large internal tables, so
// building one per request kept the garbage collector busy. Reset gives a
// writer the state New* gives it, so the output bytes are unchanged.
var (
	gzipPool = sync.Pool{New: func() any {
		zw, _ := gzip.NewWriterLevel(nil, 4)
		return zw
	}}
	zlibPool   = sync.Pool{New: func() any { return zlib.NewWriter(nil) }}
	brotliPool = sync.Pool{New: func() any { return brotli.NewWriterLevel(nil, brotli.BestCompression) }}
)

func gzipBytes(b []byte) []byte {
	var buf bytes.Buffer
	zw := gzipPool.Get().(*gzip.Writer)
	zw.Reset(&buf)
	zw.Write(b)
	zw.Close()
	zw.Reset(nil)
	gzipPool.Put(zw)
	return buf.Bytes()
}

func deflateBytes(b []byte) []byte {
	var buf bytes.Buffer
	zw := zlibPool.Get().(*zlib.Writer)
	zw.Reset(&buf)
	zw.Write(b)
	zw.Close()
	zw.Reset(nil)
	zlibPool.Put(zw)
	return buf.Bytes()
}

func brotliBytes(b []byte) []byte {
	var buf bytes.Buffer
	bw := brotliPool.Get().(*brotli.Writer)
	bw.Reset(&buf)
	bw.Write(b)
	bw.Close()
	bw.Reset(nil)
	brotliPool.Put(bw)
	return buf.Bytes()
}

// zstdEncoder is already shared: EncodeAll is safe for concurrent use.
var zstdEncoder, _ = zstd.NewWriter(nil)

func zstdBytes(b []byte) []byte {
	return zstdEncoder.EncodeAll(b, nil)
}

func externalURL(ri *reqInfo, path string) string {
	return ri.scheme() + "://" + ri.r.Host + path
}

func redirectNTimes(ri *reqInfo, n int64) *response {
	if n <= 0 {
		return internalError() // assert n > 0
	}
	absolute := strings.ToLower(ri.args.Get("absolute")) == "true"
	if n == 1 {
		if absolute {
			return redirectResponse(externalURL(ri, "/get"))
		}
		return redirectResponse("/get")
	}
	if absolute {
		return redirectResponse(externalURL(ri, fmt.Sprintf("/absolute-redirect/%d", n-1)))
	}
	return redirectResponse(fmt.Sprintf("/relative-redirect/%d", n-1))
}

func relativeRedirect(ri *reqInfo, n int64) *response {
	if n <= 0 {
		return internalError()
	}
	resp := textResponse(302, htmlType, "")
	if n == 1 {
		resp.header.Set("Location", "/get")
	} else {
		resp.header.Set("Location", fmt.Sprintf("/relative-redirect/%d", n-1))
	}
	return resp
}

func absoluteRedirect(ri *reqInfo, n int64) *response {
	if n <= 0 {
		return internalError()
	}
	if n == 1 {
		return redirectResponse(externalURL(ri, "/get"))
	}
	return redirectResponse(externalURL(ri, fmt.Sprintf("/absolute-redirect/%d", n-1)))
}

func redirectTo(ri *reqInfo) *response {
	target := redirectToArg(ri, "url")
	if target == "" {
		return errorResponse(400, "missing required query parameter: url")
	}
	if reason := unsafeRedirectTarget(target); reason != "" {
		return textResponse(403, "text/plain; charset=utf-8", "Forbidden redirect target: "+reason+"\n")
	}
	if !redirectAllowed(target, allowedRedirect) {
		return textResponse(403, "text/plain; charset=utf-8", forbiddenRedirectMessage(allowedRedirect))
	}
	resp := textResponse(302, htmlType, "")
	if status := redirectToArg(ri, "status_code"); status != "" {
		code, err := parseInteger(status)
		if err != nil {
			return errorResponse(400, "invalid status code: "+err.Error())
		}
		if code >= 300 && code < 400 {
			resp.status = int(code)
		}
	}
	resp.header.Set("Location", iriToURI(target))
	return resp
}

// orderedObject is a JSON object that keeps its keys in insertion order,
// like a Python dict passed to json.dumps.
type orderedObject []orderedField

type orderedField struct {
	key   string
	value any
}

func (o orderedObject) MarshalJSON() ([]byte, error) {
	var buf bytes.Buffer
	buf.WriteByte('{')
	for i, f := range o {
		if i > 0 {
			buf.WriteByte(',')
		}
		buf.Write(bytes.TrimSuffix(marshalJSON(f.key, false), []byte("\n")))
		buf.WriteByte(':')
		buf.Write(bytes.TrimSuffix(marshalJSON(f.value, false), []byte("\n")))
	}
	buf.WriteByte('}')
	return buf.Bytes(), nil
}

// orderedArgs is semiflatten(request.args) with the keys in query order.
func orderedArgs(args multiDict) orderedObject {
	out := orderedObject{}
	for _, k := range args.Keys() {
		vals := args.GetAll(k)
		if len(vals) == 1 {
			out = append(out, orderedField{k, vals[0]})
		} else {
			out = append(out, orderedField{k, vals})
		}
	}
	return out
}

func pairsObject(pairs []pair) orderedObject {
	out := orderedObject{}
	for _, p := range pairs {
		out = append(out, orderedField{p.Key, p.Value})
	}
	return out
}

func streamMessages(w http.ResponseWriter, ri *reqInfo) {
	n, ok := routeInt(ri, "n")
	if !ok {
		notFound().send(w)
		return
	}
	n = min(n, 100)
	// json.dumps(get_dict("url", "args", "headers", "origin") + id): dict
	// order, default separators, ASCII only.
	line := orderedObject{
		{"url", ri.url()},
		{"args", orderedArgs(ri.args)},
		{"headers", pairsObject(ri.orderedHeaders())},
		{"origin", ri.origin()},
		{"id", int64(0)},
	}
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(200)
	for i := int64(0); i < n; i++ {
		line[4].value = i
		w.Write(pySeparators(marshalJSON(line, false)))
	}
	flush(w)
}

func flush(w http.ResponseWriter) {
	if f, ok := w.(http.Flusher); ok {
		f.Flush()
	}
}

// pySeparators turns Go's compact JSON into json.dumps' default ", " and
// ": " separators.
func pySeparators(b []byte) []byte {
	var out bytes.Buffer
	inString, escaped := false, false
	for _, c := range b {
		out.WriteByte(c)
		switch {
		case inString && escaped:
			escaped = false
		case inString && c == '\\':
			escaped = true
		case c == '"':
			inString = !inString
		case !inString && (c == ',' || c == ':'):
			out.WriteByte(' ')
		}
	}
	return out.Bytes()
}

// weightedChoice picks a value by weighted random selection.
func weightedChoice(values []int64, weights []float64) int64 {
	total := 0.0
	cum := make([]float64, len(weights))
	for i, w := range weights {
		total += w
		cum[i] = total
	}
	x := mathrand.Float64() * total
	i := sort.Search(len(cum), func(i int) bool { return cum[i] > x })
	if i >= len(values) {
		i = len(values) - 1
	}
	return values[i]
}

func invalidStatus() *response {
	return textResponse(400, htmlType, "Invalid status code")
}

func viewStatusCode(ri *reqInfo) *response {
	codes := ri.r.PathValue("codes")
	if !strings.Contains(codes, ",") {
		code, err := pyInt(codes)
		if err != nil {
			return invalidStatus()
		}
		return statusWithOptionalBody(ri, code)
	}
	var values []int64
	var weights []float64
	for _, choice := range strings.Split(codes, ",") {
		code, weight := choice, "1"
		if strings.Contains(choice, ":") {
			parts := strings.Split(choice, ":")
			if len(parts) != 2 {
				return invalidStatus()
			}
			code, weight = parts[0], parts[1]
		}
		c, err := pyInt(code)
		if err != nil {
			return invalidStatus()
		}
		wt, err := pyFloat(weight)
		if err != nil {
			return invalidStatus()
		}
		values = append(values, c)
		weights = append(weights, wt)
	}
	return statusWithOptionalBody(ri, weightedChoice(values, weights))
}

// statusWithOptionalBody is status_code(code) plus, with ?body=1 or true,
// the code's reason phrase as JSON or plain text.
func statusWithOptionalBody(ri *reqInfo, code64 int64) *response {
	if code64 < 100 || code64 > 999 {
		return invalidStatus()
	}
	code := int(code64)
	resp := statusCodeResponse(code)
	switch code {
	case 204, 205, 304, 402, 406, 418:
		return resp
	}
	if !isTrueParam(ri.args.Get("body")) || code < 200 {
		return resp
	}
	description, ok := statusPhrases[code]
	if !ok {
		description = "Unknown Status"
	}
	resp.header.Add("Vary", "Accept")
	if prefersJSON(ri.r.Header.Values("Accept")) {
		resp.body = []byte(fmt.Sprintf("{\n  \"code\": %d,\n  \"description\": %s\n}\n", code, jsonQuote(description)))
		resp.header.Set("Content-Type", "application/json")
	} else {
		resp.body = []byte(fmt.Sprintf("%d %s\n", code, description))
		resp.header.Set("Content-Type", "text/plain")
	}
	return resp
}

type headerEntry struct{ key, value string }

func responseHeaders(ri *reqInfo) *response {
	status, statusErr := responseHeadersStatus(ri)
	if statusErr != "" {
		return textResponse(400, "text/plain; charset=utf-8", statusErr+"\n")
	}
	var pairs []pair
	for _, p := range ri.args {
		if status != 0 && p.Key == "status" {
			continue
		}
		pairs = append(pairs, p)
	}
	var contentTypes []string
	for _, p := range pairs {
		if strings.ToLower(p.Key) == "content-type" {
			contentTypes = append(contentTypes, p.Value)
		}
	}
	if refusal := contentTypeRefusal(contentTypes); refusal != "" {
		return textResponse(400, "text/plain; charset=utf-8", refusal+"\n")
	}
	host := requestCookieHost(ri)
	for _, p := range pairs {
		if strings.ToLower(p.Key) == "set-cookie" {
			if e := setCookieError(p.Value, host); e != "" {
				return errorResponse(400, e)
			}
		}
	}
	var user []headerEntry
	escape := false
	for _, p := range pairs {
		if callerMayNotSet(p.Key) {
			continue
		}
		key := p.Key
		if strings.ToLower(key) == "content-type" {
			key = "Content-Type"
			if !isInertMediaType(p.Value) {
				escape = true
			}
		}
		user = append(user, headerEntry{key, p.Value})
	}

	// The response headers as Werkzeug would hold them after jsonify(d) and
	// adding the caller's headers.
	withUser := func(body []byte) []headerEntry {
		h := []headerEntry{{"Content-Type", "application/json"}, {"Content-Length", strconv.Itoa(len(body))}}
		for _, e := range user {
			if e.key == "Content-Type" {
				h[0].value = e.value
			} else {
				h = append(h, e)
			}
		}
		return h
	}
	body := marshalJSON(initialLists(user), true)
	current := []headerEntry{{"Content-Type", "application/json"}, {"Content-Length", strconv.Itoa(len(body))}}
	// The echo lists its own Content-Length, so repeat until it is stable.
	for {
		d := map[string]any{}
		for _, e := range current {
			var values []string
			for _, o := range current {
				if strings.EqualFold(o.key, e.key) {
					values = append(values, o.value)
				}
			}
			key := e.key
			if escape {
				key = escapeHTML(key)
				for i := range values {
					values[i] = escapeHTML(values[i])
				}
			}
			if len(values) == 1 {
				d[key] = values[0]
			} else {
				d[key] = values
			}
		}
		newBody := marshalJSON(d, true)
		current = withUser(newBody)
		changed := !bytes.Equal(newBody, body)
		body = newBody
		if !changed {
			break
		}
	}
	// Werkzeug refuses a header value with a line break (a 500).
	for _, e := range user {
		if strings.ContainsAny(e.value, "\r\n") {
			return internalError()
		}
	}
	// gunicorn validates every header the app sends, in order.
	for _, e := range current {
		if resp := gunicornHeaderCheck(e.key, e.value); resp != nil {
			return resp
		}
	}
	resp := newResponse(200, "", body)
	for _, e := range current {
		if e.key == "Content-Length" {
			continue
		}
		// gunicorn encodes header text as latin-1.
		value := latin1Bytes(e.value)
		if e.key == "Content-Type" {
			resp.header["Content-Type"] = []string{value}
			continue
		}
		resp.header[e.key] = append(resp.header[e.key], value)
	}
	if status != 0 {
		resp.status = status
	}
	return resp
}

// initialLists is MultiDict.lists() of the caller's headers.
func initialLists(user []headerEntry) [][]any {
	var out [][]any
	index := map[string]int{}
	for _, e := range user {
		if i, ok := index[e.key]; ok {
			out[i][1] = append(out[i][1].([]string), e.value)
			continue
		}
		index[e.key] = len(out)
		out = append(out, []any{e.key, []string{e.value}})
	}
	if out == nil {
		out = [][]any{}
	}
	return out
}

func viewCookies(ri *reqInfo) *response {
	cookies := map[string]any{}
	for _, p := range ri.cookies().FirstValues() {
		cookies[p.Key] = p.Value
	}
	if !ri.args.Has("show_env") {
		for _, k := range envCookies {
			delete(cookies, k)
		}
	}
	return jsonResponse(200, map[string]any{"cookies": cookies})
}

func setCookie(ri *reqInfo) *response {
	resp := redirectResponse("/cookies")
	resp.setCookie(ri.r.PathValue("name"), ri.r.PathValue("value"),
		cookieOptions{Path: "/", Secure: ri.secureCookie()})
	return resp
}

func setCookies(ri *reqInfo) *response {
	return changeCookies(ri, false)
}

func deleteCookies(ri *reqInfo) *response {
	return changeCookies(ri, true)
}

func changeCookies(ri *reqInfo, del bool) *response {
	if e := cookieDomainError(ri); e != "" {
		return errorResponse(400, e)
	}
	attrs := cookieAttributes(ri)
	attrs.Delete = del
	resp := redirectResponse("/cookies")
	for _, p := range ri.args.FirstValues() {
		if _, isAttr := cookieAttributeName(p.Key); isAttr {
			continue
		}
		value := p.Value
		if del {
			value = ""
		}
		resp.setCookie(p.Key, value, attrs)
	}
	return resp
}

func basicAuth(ri *reqInfo, failStatus int) *response {
	user, passwd := ri.r.PathValue("user"), ri.r.PathValue("passwd")
	if !checkBasicAuth(ri, user, passwd) {
		return statusCodeResponse(failStatus)
	}
	return jsonResponse(200, map[string]any{"authenticated": true, "user": user})
}

func bearerAuth(ri *reqInfo) *response {
	authorization := ri.headerValue("Authorization")
	if !strings.HasPrefix(authorization, "Bearer ") {
		resp := textResponse(401, htmlType, "")
		resp.header.Set("WWW-Authenticate", "Bearer")
		return resp
	}
	token := strings.TrimPrefix(authorization, "Bearer ")
	return jsonResponse(200, map[string]any{"authenticated": true, "token": token})
}

func digestAuth(ri *reqInfo) *response {
	user, passwd := ri.r.PathValue("user"), ri.r.PathValue("passwd")
	algorithm := ri.r.PathValue("algorithm")
	staleAfter := ri.r.PathValue("stale_after")
	if staleAfter == "" {
		staleAfter = "never"
	}
	requireCookie := false
	switch strings.ToLower(ri.args.Get("require-cookie")) {
	case "1", "t", "true":
		requireCookie = true
	}
	if algorithm != "MD5" && algorithm != "SHA-256" && algorithm != "SHA-512" {
		algorithm = "MD5"
	}
	var qop *string
	switch q := ri.r.PathValue("qop"); q {
	case "none":
		empty := ""
		qop = &empty
	case "auth", "auth-int":
		qop = &q
	}
	secure := ri.secureCookie()
	cookie := func(resp *response, name, value string) {
		resp.setCookie(name, value, cookieOptions{Path: "/", Secure: secure})
	}

	authHeader := ri.headerValue("Authorization")
	var credentials *authorization
	if authHeader != "" {
		credentials = parseDigestAuthorization(authHeader)
	}
	_, hasCookieHeader := ri.r.Header["Cookie"]
	if authHeader == "" || credentials == nil || credentials.scheme != "digest" ||
		(requireCookie && !hasCookieHeader) {
		resp := digestChallenge(ri, qop, algorithm, false)
		cookie(resp, "stale_after", staleAfter)
		cookie(resp, "fake", "fake_value")
		return resp
	}
	cookies := ri.cookies()
	if fake, _ := cookies.Lookup("fake"); requireCookie && fake != "fake_value" {
		resp := jsonResponse(403, map[string]any{"errors": []string{"missing cookie set on challenge"}})
		cookie(resp, "fake", "fake_value")
		return resp
	}
	currentNonce := credentials.params["nonce"]
	staleAfterValue, hasStaleAfter := cookies.Lookup("stale_after")
	lastNonce, hasLastNonce := cookies.Lookup("last_nonce")
	if (hasLastNonce && currentNonce == lastNonce) || (hasStaleAfter && staleAfterValue == "0") {
		resp := digestChallenge(ri, qop, algorithm, true)
		cookie(resp, "stale_after", staleAfter)
		cookie(resp, "last_nonce", currentNonce)
		cookie(resp, "fake", "fake_value")
		return resp
	}
	ok, err := checkDigestAuth(ri, user, passwd)
	if err != nil {
		return internalError()
	}
	if !ok {
		resp := digestChallenge(ri, qop, algorithm, false)
		cookie(resp, "stale_after", staleAfter)
		cookie(resp, "last_nonce", currentNonce)
		cookie(resp, "fake", "fake_value")
		return resp
	}
	resp := jsonResponse(200, map[string]any{"authenticated": true, "user": user})
	cookie(resp, "fake", "fake_value")
	if staleAfterValue != "" {
		cookie(resp, "stale_after", nextStaleAfterValue(staleAfterValue))
	}
	return resp
}

func delayResponse(ri *reqInfo) *response {
	delay, err := parseSeconds(ri.r.PathValue("delay"))
	if err != nil {
		return errorResponse(400, "invalid duration: "+err.Error())
	}
	if delay < 0 {
		return errorResponse(400, "invalid duration: duration "+pyG(delay)+"s shorter than 0s")
	}
	delay = wholeMilliseconds(min(delay, 10))
	time.Sleep(time.Duration(delay * float64(time.Second)))
	resp := jsonResponse(200, ri.dict("url", "args", "form", "data", "origin", "headers", "files"))
	resp.header.Set("Server-Timing", serverTiming([]timing{{"initial_delay", delay, "initial delay"}}))
	return resp
}

// pyG formats a float like Python's %g.
func pyG(f float64) string {
	switch {
	case math.IsInf(f, 1):
		return "inf"
	case math.IsInf(f, -1):
		return "-inf"
	}
	s := strconv.FormatFloat(f, 'g', 6, 64)
	if strings.Contains(s, "e") {
		mant, exp, _ := strings.Cut(s, "e")
		sign := exp[0]
		digits := strings.TrimLeft(exp[1:], "0")
		if len(digits) < 2 {
			digits = strings.Repeat("0", 2-len(digits)) + digits
		}
		return mant + "e" + string(sign) + digits
	}
	return s
}

// sleepSeconds sleeps; a negative duration does not sleep.
func sleepSeconds(s float64) {
	if s > 0 {
		time.Sleep(time.Duration(s * float64(time.Second)))
	}
}

// ceilDiv is Python's -(-a // b).
func ceilDiv(a, b int64) int64 {
	q := a / b
	if a%b != 0 && (a > 0) == (b > 0) {
		q++
	}
	return q
}

func drip(w http.ResponseWriter, ri *reqInfo) {
	args := ri.args.FirstValues()
	argFloat := func(name string, def float64) (float64, error) {
		if v, ok := args.Lookup(name); ok {
			return pyFloat(v)
		}
		return def, nil
	}
	argInt := func(name string, def int64) (int64, error) {
		if v, ok := args.Lookup(name); ok {
			return pyInt(v)
		}
		return def, nil
	}
	duration, err1 := argFloat("duration", 2)
	numbytes, err2 := argInt("numbytes", 10)
	code, err3 := argInt("code", 200)
	delay, err4 := argFloat("delay", 0)
	if err1 != nil || err2 != nil || err3 != nil || err4 != nil || code < 200 || code > 999 {
		internalError().send(w)
		return
	}
	numbytes = min(numbytes, 10*1024*1024)
	if numbytes <= 0 {
		textResponse(400, htmlType, "number of bytes must be positive").send(w)
		return
	}
	delay = wholeMilliseconds(delay)
	duration = wholeMilliseconds(duration)
	pause := duration
	if numbytes > 1 {
		pause = float64(ceilDiv(int64(math.RoundToEven(duration*1e9)), numbytes-1)) / 1e9
	}
	sleepSeconds(delay)

	h := w.Header()
	h.Set("Content-Type", "application/octet-stream")
	h.Set("Server-Timing", serverTiming([]timing{
		{"total_duration", delay + duration, "total request duration"},
		{"initial_delay", delay, "initial delay"},
		{"write_duration", duration, "duration of writes after initial delay"},
		{"pause_per_write", pause, "computed pause between writes"},
	}))
	if !isTrueParam(args.Get("chunked")) {
		h.Set("Content-Length", strconv.FormatInt(numbytes, 10))
	}
	w.WriteHeader(int(code))
	if ri.r.Method == http.MethodHead {
		return
	}
	if pause == 0 {
		w.Write(bytes.Repeat([]byte("*"), int(numbytes)))
		flush(w)
		return
	}
	for i := int64(0); i < numbytes; i++ {
		if _, err := w.Write([]byte("*")); err != nil {
			return
		}
		flush(w)
		if i < numbytes-1 {
			sleepSeconds(pause)
		}
	}
}

func decodeBase64(ri *reqInfo) *response {
	decoded, ok := pyURLSafeB64Decode(ri.r.PathValue("value"))
	text := string(decoded)
	if !ok {
		text = "Incorrect Base64 data try: SFRUUEJJTiBpcyBhd2Vzb21l"
	}
	return textResponse(200, "text/plain; charset=utf-8", text)
}

// pyURLSafeB64Decode is base64.urlsafe_b64decode plus a UTF-8 check:
// characters outside the alphabet are dropped, padding must be right.
func pyURLSafeB64Decode(s string) ([]byte, bool) {
	var b strings.Builder
	for _, c := range s {
		switch {
		case c == '-':
			b.WriteByte('+')
		case c == '_':
			b.WriteByte('/')
		case c < 0x80 && (c == '=' || c == '+' || c == '/' || ('a' <= c && c <= 'z') ||
			('A' <= c && c <= 'Z') || ('0' <= c && c <= '9')):
			b.WriteRune(c)
		}
	}
	data, err := base64.StdEncoding.DecodeString(b.String())
	if err != nil {
		return nil, false
	}
	if !utf8.Valid(data) {
		return nil, false
	}
	return data, true
}

func cache(ri *reqInfo) *response {
	conditional := false
	if v, ok := ri.r.Header["If-Modified-Since"]; ok && strings.Join(v, ",") != "" {
		conditional = true
	} else if _, ok := ri.r.Header["If-None-Match"]; ok {
		conditional = true
	}
	if conditional {
		return statusCodeResponse(304)
	}
	resp := viewGet(ri)
	resp.header.Set("Last-Modified", httpDate(time.Now()))
	resp.header.Set("ETag", `"`+strings.ReplaceAll(uuid4(), "-", "")+`"`)
	return resp
}

func etag(ri *reqInfo) *response {
	tag := ri.r.PathValue("etag")
	ifNoneMatch := parseMultiValueHeader(ri.headerValue("If-None-Match"))
	ifMatch := parseMultiValueHeader(ri.headerValue("If-Match"))
	contains := func(list []string, s string) bool {
		for _, v := range list {
			if v == s {
				return true
			}
		}
		return false
	}
	if len(ifNoneMatch) > 0 {
		if contains(ifNoneMatch, tag) || contains(ifNoneMatch, "*") {
			resp := statusCodeResponse(304)
			resp.header.Set("ETag", tag)
			return resp
		}
	} else if len(ifMatch) > 0 {
		if !contains(ifMatch, tag) && !contains(ifMatch, "*") {
			return statusCodeResponse(412)
		}
	}
	resp := viewGet(ri)
	resp.header.Set("ETag", tag)
	return resp
}

// seedRandom is random.Random(int(params["seed"])) with a case-insensitive
// lookup; ok is false when the seed is not an integer.
func seedRandom(ri *reqInfo) (*pyRandom, bool) {
	seedText, hasSeed := ri.args.ciGet("seed")
	if !hasSeed {
		return newPyRandom(nil), true
	}
	s := strings.ReplaceAll(strings.TrimSpace(seedText), "_", "")
	if !pyIntRe.MatchString(strings.TrimSpace(seedText)) {
		return nil, false
	}
	seed, ok := new(big.Int).SetString(strings.TrimPrefix(s, "+"), 10)
	if !ok {
		return nil, false
	}
	return newPyRandom(seed), true
}

func randomBytes(ri *reqInfo, n int64) *response {
	n = min(n, 100*1024)
	rng, ok := seedRandom(ri)
	if !ok {
		return internalError()
	}
	data := make([]byte, n)
	for i := range data {
		data[i] = rng.randByte()
	}
	return newResponse(200, "application/octet-stream", data)
}

func chunkSizeParam(ri *reqInfo) (int64, bool) {
	v, ok := ri.args.ciGet("chunk_size")
	if !ok {
		return 10 * 1024, true
	}
	n, err := pyInt(v)
	if err != nil {
		return 0, false
	}
	return max(1, n), true
}

func streamRandomBytes(w http.ResponseWriter, ri *reqInfo) {
	n, ok := routeInt(ri, "n")
	if !ok {
		notFound().send(w)
		return
	}
	n = min(n, 100*1024)
	rng, ok1 := seedRandom(ri)
	chunkSize, ok2 := chunkSizeParam(ri)
	if !ok1 || !ok2 {
		internalError().send(w)
		return
	}
	w.Header().Set("Content-Type", "application/octet-stream")
	w.WriteHeader(200)
	chunk := make([]byte, 0, min(chunkSize, n))
	for i := int64(0); i < n; i++ {
		chunk = append(chunk, rng.randByte())
		if int64(len(chunk)) == chunkSize {
			w.Write(chunk)
			flush(w)
			chunk = chunk[:0]
		}
	}
	if len(chunk) > 0 {
		w.Write(chunk)
	}
	flush(w)
}

func rangeRequest(w http.ResponseWriter, ri *reqInfo) {
	numbytes, ok := routeInt(ri, "numbytes")
	if !ok {
		notFound().send(w)
		return
	}
	etagValue := fmt.Sprintf("range%d", numbytes)
	if numbytes <= 0 || numbytes > 100*1024 {
		resp := textResponse(404, htmlType, "number of bytes must be in the range (0, 102400]")
		resp.header.Set("ETag", etagValue)
		resp.header.Set("Accept-Ranges", "bytes")
		resp.send(w)
		return
	}
	chunkSize, ok := chunkSizeParam(ri)
	duration := 0.0
	if v, has := ri.args.FirstValues().Lookup("duration"); has {
		d, err := pyFloat(v)
		if err != nil {
			ok = false
		}
		duration = d
	}
	if !ok {
		internalError().send(w)
		return
	}
	pausePerByte := duration / float64(numbytes)

	rangeHeader := ""
	for k, v := range ri.headers() {
		if strings.EqualFold(k, "range") {
			rangeHeader = v
		}
	}
	first, last := getRequestRange(rangeHeader, numbytes)
	if first > last || first < 0 || first >= numbytes || last < 0 || last >= numbytes {
		resp := textResponse(416, htmlType, "")
		resp.header.Set("ETag", etagValue)
		resp.header.Set("Accept-Ranges", "bytes")
		resp.header.Set("Content-Range", fmt.Sprintf("bytes */%d", numbytes))
		resp.send(w)
		return
	}
	h := w.Header()
	h.Set("Content-Type", "application/octet-stream")
	h.Set("ETag", etagValue)
	h.Set("Accept-Ranges", "bytes")
	h.Set("Content-Length", strconv.FormatInt(last+1-first, 10))
	h.Set("Content-Range", fmt.Sprintf("bytes %d-%d/%d", first, last, numbytes))
	if first == 0 && last == numbytes-1 {
		w.WriteHeader(200)
	} else {
		w.WriteHeader(206)
	}
	if ri.r.Method == http.MethodHead {
		return
	}
	chunk := make([]byte, 0, min(chunkSize, last+1-first))
	for i := first; i <= last; i++ {
		chunk = append(chunk, byte('a'+i%26))
		if int64(len(chunk)) == chunkSize {
			if _, err := w.Write(chunk); err != nil {
				return
			}
			flush(w)
			sleepSeconds(pausePerByte * float64(chunkSize))
			chunk = chunk[:0]
		}
	}
	if len(chunk) > 0 {
		sleepSeconds(pausePerByte * float64(len(chunk)))
		w.Write(chunk)
	}
	flush(w)
}

func linkPage(ri *reqInfo) *response {
	n, ok1 := routeInt(ri, "n")
	offset, ok2 := routeInt(ri, "offset")
	if !ok1 || !ok2 {
		return notFound()
	}
	n = min(max(1, n), 200)
	var b strings.Builder
	b.WriteString("<html><head><title>Links</title></head><body>")
	for i := int64(0); i < n; i++ {
		if i == offset {
			fmt.Fprintf(&b, "%d ", i)
		} else {
			fmt.Fprintf(&b, "<a href='/links/%d/%d'>%d</a> ", n, i, i)
		}
	}
	b.WriteString("</body></html>")
	return textResponse(200, htmlType, b.String())
}
