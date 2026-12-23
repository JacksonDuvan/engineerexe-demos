// Command httpbin-go is a Go port of httpbin (postmanlabs, ISC license):
// an HTTP request and response service.
package main

import (
	"bufio"
	"fmt"
	"log"
	"net"
	"net/http"
	"os"
	"sort"
	"strings"
)

func main() {
	addr := os.Getenv("BIND")
	if addr == "" {
		addr = "127.0.0.1:18084"
	}
	srv := &http.Server{Addr: addr, Handler: newApp(), ConnContext: connContext}
	ln, err := net.Listen("tcp", addr)
	if err != nil {
		log.Fatal(err)
	}
	log.Printf("httpbin-go listening on %s", addr)
	log.Fatal(srv.Serve(recordingListener{ln}))
}

// app is the whole service: routing plus what Flask's before_request and
// after_request hooks do.
type app struct {
	mux *http.ServeMux
}

func newApp() *app {
	a := &app{mux: http.NewServeMux()}
	registerRoutes(a.mux)
	return a
}

func (a *app) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	hw := &hookWriter{ResponseWriter: w, r: r}
	defer func() {
		if err := recover(); err != nil {
			if err == http.ErrAbortHandler {
				panic(err)
			}
			log.Printf("panic serving %s %s: %v", r.Method, r.URL, err)
			if !hw.wrote {
				internalError().send(hw)
			}
		}
	}()
	r = withInfo(r)
	// /dump/request answers every method, even ones no route lists.
	if r.URL.Path == "/dump/request" {
		dumpRequest(info(r)).send(hw)
		return
	}
	h, pattern := a.mux.Handler(r)
	if pattern == "" {
		a.routingError(hw, r, h)
		return
	}
	a.mux.ServeHTTP(hw, r)
}

// routingError answers a request no route takes: Werkzeug's 404 and 405
// pages, and Flask's automatic OPTIONS answer.
func (a *app) routingError(w http.ResponseWriter, r *http.Request, h http.Handler) {
	probe := &headerProbe{header: http.Header{}}
	h.ServeHTTP(probe, r)
	if probe.status == http.StatusMovedPermanently || probe.status == http.StatusTemporaryRedirect ||
		probe.status == http.StatusPermanentRedirect {
		// ServeMux path cleaning, like Werkzeug's merge_slashes redirect.
		resp := textResponse(probe.status, htmlType, "")
		resp.header.Set("Location", probe.header.Get("Location"))
		resp.send(w)
		return
	}
	if probe.status != http.StatusMethodNotAllowed {
		notFound().send(w)
		return
	}
	methods := strings.Split(probe.header.Get("Allow"), ", ")
	methods = append(methods, "OPTIONS")
	sort.Strings(methods)
	allow := strings.Join(methods, ", ")
	if r.Method == http.MethodOptions {
		resp := textResponse(200, htmlType, "")
		resp.header.Set("Allow", allow)
		resp.send(w)
		return
	}
	resp := werkzeugErrorPage(405, "The method is not allowed for the requested URL.")
	resp.header.Set("Allow", allow)
	resp.send(w)
}

// headerProbe captures what ServeMux's own 404/405/redirect handler writes.
type headerProbe struct {
	header http.Header
	status int
}

func (p *headerProbe) Header() http.Header         { return p.header }
func (p *headerProbe) Write(b []byte) (int, error) { return len(b), nil }
func (p *headerProbe) WriteHeader(code int)        { p.status = code }

// hookWriter adds the after_request headers just before the status line is
// written, so they replace anything a handler set.
type hookWriter struct {
	http.ResponseWriter
	r     *http.Request
	wrote bool
}

func (w *hookWriter) applyAfterRequest() {
	if w.wrote {
		return
	}
	w.wrote = true
	h := w.Header()
	dropHopByHop(h)
	setHeaderCI(h, "X-Content-Type-Options", "nosniff")
	origin := w.r.Header.Get("Origin")
	if _, ok := w.r.Header["Origin"]; !ok {
		origin = "*"
	}
	setHeaderCI(h, "Access-Control-Allow-Origin", origin)
	setHeaderCI(h, "Access-Control-Allow-Credentials", "true")
	setHeaderCI(h, "Access-Control-Expose-Headers", "WWW-Authenticate")
	if w.r.Method == http.MethodOptions {
		setHeaderCI(h, "Access-Control-Allow-Methods", "GET, POST, PUT, DELETE, PATCH, OPTIONS")
		setHeaderCI(h, "Access-Control-Max-Age", "3600")
		if v, ok := w.r.Header["Access-Control-Request-Headers"]; ok {
			setHeaderCI(h, "Access-Control-Allow-Headers", strings.Join(v, ","))
		}
	}
}

func (w *hookWriter) WriteHeader(code int) {
	w.applyAfterRequest()
	w.ResponseWriter.WriteHeader(code)
}

func (w *hookWriter) Write(b []byte) (int, error) {
	if !w.wrote {
		w.WriteHeader(http.StatusOK)
	}
	return w.ResponseWriter.Write(b)
}

func (w *hookWriter) Flush() {
	if !w.wrote {
		w.WriteHeader(http.StatusOK)
	}
	if f, ok := w.ResponseWriter.(http.Flusher); ok {
		f.Flush()
	}
}

func (w *hookWriter) Unwrap() http.ResponseWriter { return w.ResponseWriter }

// hopByHop are the response headers gunicorn drops from what the app
// sends (it writes its own Server, Date and Connection).
var hopByHop = setOf("connection", "keep-alive", "proxy-authenticate", "proxy-authorization",
	"te", "trailers", "transfer-encoding", "upgrade", "server", "date")

// dropHopByHop applies gunicorn's process_headers to the app's headers:
// hop-by-hop headers are dropped and values lose surrounding spaces/tabs.
func dropHopByHop(h http.Header) {
	for k, vals := range h {
		lk := strings.ToLower(k)
		if hopByHop[lk] {
			if lk == "upgrade" {
				var kept []string
				for _, v := range vals {
					if strings.ToLower(strings.Trim(v, " \t")) == "websocket" {
						kept = append(kept, v)
					}
				}
				if kept != nil {
					h[k] = kept
					continue
				}
			}
			delete(h, k)
			continue
		}
		for i, v := range vals {
			vals[i] = strings.Trim(v, " \t")
		}
	}
}

// setHeaderCI replaces every spelling of a header name with one value.
func setHeaderCI(h http.Header, name, value string) {
	for k := range h {
		if strings.EqualFold(k, name) {
			delete(h, k)
		}
	}
	h.Set(name, value)
}

// sendInformational writes a 1xx status as the final answer, as a WSGI
// server does; net/http would treat it as an interim response.
func sendInformational(w http.ResponseWriter, resp *response) {
	if hw, ok := w.(*hookWriter); ok {
		for k, v := range resp.header {
			hw.Header()[k] = v
		}
		hw.applyAfterRequest()
	}
	conn, buf, err := http.NewResponseController(w).Hijack()
	if err != nil {
		w.WriteHeader(http.StatusInternalServerError)
		return
	}
	defer conn.Close()
	writeRawHead(buf.Writer, resp.status, w.Header())
	buf.Flush()
}

func writeRawHead(bw *bufio.Writer, status int, h http.Header) {
	phrase := werkzeugPhrases[status]
	if phrase == "" {
		phrase = "UNKNOWN"
	}
	fmt.Fprintf(bw, "HTTP/1.1 %d %s\r\n", status, strings.ToUpper(phrase))
	h.Del("Content-Length")
	h.Write(bw)
	fmt.Fprintf(bw, "Connection: close\r\n\r\n")
}
