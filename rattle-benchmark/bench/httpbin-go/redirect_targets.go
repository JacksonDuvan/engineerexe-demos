package main

// Decides whether /redirect-to may send a client to a target: internal
// addresses and hosts, other schemes and malformed targets are refused.

import (
	"errors"
	"net/netip"
	"regexp"
	"sort"
	"strconv"
	"strings"
)

var blockedHostSuffixes = []string{
	"localhost", "internal", "local", "localdomain",
	"nip.io", "sslip.io", "xip.io", "localtest.me", "lvh.me",
}

var blockedHostNames = setOf("metadata", "instance-data")

var internalNetworks = mustPrefixes(
	"127.0.0.0/8", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16",
	"169.254.0.0/16", "224.0.0.0/4", "0.0.0.0/8", "100.64.0.0/10",
	"192.0.0.0/24", "198.18.0.0/15", "240.0.0.0/4",
	"::1/128", "::/128", "fc00::/7", "fe80::/10", "ff00::/8", "fec0::/10",
	"64:ff9b:1::/48",
)

// embeddedIPv4Networks are IPv6 ranges whose last 32 bits are the IPv4
// address the traffic reaches.
var embeddedIPv4Networks = mustPrefixes("64:ff9b::/96", "::/96")

func mustPrefixes(cidrs ...string) []netip.Prefix {
	out := make([]netip.Prefix, len(cidrs))
	for i, c := range cidrs {
		out[i] = netip.MustParsePrefix(c)
	}
	return out
}

var (
	schemeRe   = regexp.MustCompile(`^([A-Za-z][A-Za-z0-9+.-]*):`)
	ipvFuture  = regexp.MustCompile(`^v[a-fA-F0-9]+\.[a-zA-Z0-9\-._~!$&'()*+,;=:]+$`)
	errInvalid = errors.New("invalid URL")
)

const schemeChars = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+-."

// splitResult mirrors Python's urllib.parse.SplitResult.
type splitResult struct {
	scheme, netloc, path, query, fragment string
}

// urlsplit ports Python 3.12's urllib.parse.urlsplit, including its
// ValueError for malformed bracketed hosts.
func urlsplit(url string) (splitResult, error) {
	var res splitResult
	url = strings.TrimLeft(url, "\x00\x01\x02\x03\x04\x05\x06\x07\x08\t\n\x0b\x0c\r\x0e\x0f\x10\x11\x12\x13\x14\x15\x16\x17\x18\x19\x1a\x1b\x1c\x1d\x1e\x1f ")
	url = strings.NewReplacer("\t", "", "\r", "", "\n", "").Replace(url)
	if i := strings.IndexByte(url, ':'); i > 0 && isASCIILetter(url[0]) {
		ok := true
		for j := 0; j < i; j++ {
			if strings.IndexByte(schemeChars, url[j]) < 0 {
				ok = false
				break
			}
		}
		if ok {
			res.scheme, url = strings.ToLower(url[:i]), url[i+1:]
		}
	}
	if strings.HasPrefix(url, "//") {
		delim := len(url)
		for _, c := range "/?#" {
			if w := strings.IndexRune(url[2:], c); w >= 0 && w+2 < delim {
				delim = w + 2
			}
		}
		res.netloc, url = url[2:delim], url[delim:]
		open, close := strings.Contains(res.netloc, "["), strings.Contains(res.netloc, "]")
		if open != close {
			return res, errInvalid
		}
		if open && close {
			if err := checkBracketedNetloc(res.netloc); err != nil {
				return res, err
			}
		}
	}
	if i := strings.IndexByte(url, '#'); i >= 0 {
		url, res.fragment = url[:i], url[i+1:]
	}
	if i := strings.IndexByte(url, '?'); i >= 0 {
		url, res.query = url[:i], url[i+1:]
	}
	res.path = url
	return res, nil
}

func isASCIILetter(c byte) bool { return ('a' <= c && c <= 'z') || ('A' <= c && c <= 'Z') }

func checkBracketedNetloc(netloc string) error {
	hostAndPort := afterLast(netloc, "@")
	before, bracketed, open := strings.Cut(hostAndPort, "[")
	if !open {
		return nil
	}
	if before != "" {
		return errInvalid
	}
	host, port, _ := strings.Cut(bracketed, "]")
	if port != "" && !strings.HasPrefix(port, ":") {
		return errInvalid
	}
	if strings.HasPrefix(host, "v") {
		if !ipvFuture.MatchString(host) {
			return errInvalid
		}
		return nil
	}
	addr, err := netip.ParseAddr(host)
	if err != nil || addr.Is4() {
		return errInvalid
	}
	return nil
}

// afterLast is s.rpartition(sep)[2].
func afterLast(s, sep string) string {
	if i := strings.LastIndex(s, sep); i >= 0 {
		return s[i+len(sep):]
	}
	return s
}

// hostname is SplitResult.hostname: lower-cased, "" when there is none.
func (s splitResult) hostname() string {
	hostinfo := afterLast(s.netloc, "@")
	var host string
	if _, bracketed, open := strings.Cut(hostinfo, "["); open {
		host, _, _ = strings.Cut(bracketed, "]")
	} else {
		host, _, _ = strings.Cut(hostinfo, ":")
	}
	h, zone, hasZone := strings.Cut(host, "%")
	if hasZone {
		return strings.ToLower(h) + "%" + zone
	}
	return strings.ToLower(host)
}

func hasBadEscape(target string) bool {
	for i := 0; i < len(target); i++ {
		if target[i] == '%' && !(i+2 < len(target) && isHex(target[i+1]) && isHex(target[i+2])) {
			return true
		}
	}
	return false
}

// isURL reports whether target parses as a URL, by the rules Go applies.
func isURL(target string) bool {
	parts, err := urlsplit(target)
	if err != nil || hasBadEscape(target) {
		return false
	}
	_, port, _ := strings.Cut(afterLast(afterLast(parts.netloc, "@"), "]"), ":")
	if port != "" && !allDigits(port) {
		return false
	}
	first, _, _ := strings.Cut(target, "/")
	return schemeRe.MatchString(target) || !strings.Contains(first, ":")
}

func allDigits(s string) bool {
	for _, c := range s {
		if c < '0' || c > '9' {
			return false
		}
	}
	return s != ""
}

// unsafeRedirectTarget returns why target must not be a redirect target.
func unsafeRedirectTarget(target string) string {
	for _, c := range target {
		if c < ' ' || c == 0x7f || c == '\\' || c == ' ' {
			return "redirect target contains a control character, space or backslash"
		}
	}
	if !isURL(target) {
		return "invalid redirect target"
	}
	scheme, rest := "", target
	if m := schemeRe.FindStringSubmatchIndex(target); m != nil {
		scheme = strings.ToLower(target[m[2]:m[3]])
		rest = target[m[1]:]
	}
	if scheme != "" && scheme != "http" && scheme != "https" {
		return "only http and https redirect targets are allowed"
	}
	if scheme != "" && !strings.HasPrefix(rest, "/") {
		return "redirect target must use //host form"
	}
	parts, _ := urlsplit(target)
	netloc := ""
	if strings.HasPrefix(rest, "//") {
		netloc = parts.netloc
	}
	hostAndPort := afterLast(netloc, "@")
	if hostAndPort == "" && (scheme != "" || strings.HasPrefix(target, "//")) {
		return "redirect target has a scheme or // but no host"
	}
	for _, c := range hostAndPort {
		if c > '~' || c == '%' {
			return "redirect target host must be plain ASCII (use punycode)"
		}
	}
	host := ""
	if hostAndPort != "" {
		host = parts.hostname()
	}
	host = strings.TrimSuffix(host, ".")
	if host == "" {
		return ""
	}
	if internalHostName(host) {
		return "redirect target is an internal host name"
	}
	if addr, ok := parseHostAddress(host); ok && internalAddress(addr) {
		return "redirect target is an internal address"
	}
	return ""
}

func parseAllowedDomains(value string) map[string]bool {
	out := map[string]bool{}
	for _, d := range strings.Split(value, ",") {
		if d = strings.TrimSpace(d); d != "" {
			out[d] = true
		}
	}
	return out
}

// redirectAllowed: with an allowlist, an absolute target's host must be on
// it; every target must be absolute or root-relative.
func redirectAllowed(target string, allowed map[string]bool) bool {
	parts, _ := urlsplit(target)
	host := afterLast(parts.netloc, "@")
	if strings.HasPrefix(host, "[") {
		host, _, _ = strings.Cut(host[1:], "]")
	} else {
		host, _, _ = strings.Cut(host, ":")
	}
	if len(allowed) > 0 && host != "" {
		return allowed[host]
	}
	return parts.scheme != "" || strings.HasPrefix(parts.path, "/")
}

func forbiddenRedirectMessage(allowed map[string]bool) string {
	if len(allowed) == 0 {
		return ""
	}
	var lines []string
	for d := range allowed {
		lines = append(lines, "- "+d)
	}
	sort.Strings(lines)
	return "Forbidden redirect URL. Please be careful with this link.\n\n" +
		"Allowed redirect destinations:\n" + strings.Join(lines, "\n")
}

func internalHostName(host string) bool {
	if blockedHostNames[host] {
		return true
	}
	for _, suffix := range blockedHostSuffixes {
		if host == suffix || strings.HasSuffix(host, "."+suffix) {
			return true
		}
	}
	return false
}

// parseHostAddress parses an IP literal in every form clients accept,
// including inet_aton shorthand (decimal, hex, octal, fewer parts).
func parseHostAddress(host string) (netip.Addr, bool) {
	if addr, err := netip.ParseAddr(host); err == nil {
		return addr, true
	}
	return parseLooseIPv4(host)
}

func parseLooseIPv4(host string) (netip.Addr, bool) {
	parts := strings.Split(host, ".")
	if len(parts) > 4 {
		return netip.Addr{}, false
	}
	values := make([]uint64, 0, len(parts))
	for _, part := range parts {
		if strings.ToLower(part) == "0x" {
			part = "0"
		}
		v, ok := parseCNumber(part)
		if !ok {
			return netip.Addr{}, false
		}
		values = append(values, v)
	}
	last := len(values) - 1
	var number uint64
	for i, v := range values[:last] {
		if v > 0xFF {
			return netip.Addr{}, false
		}
		number |= v << (24 - 8*i)
	}
	if values[last] >= 1<<(32-8*last) {
		return netip.Addr{}, false
	}
	n := uint32(number | values[last])
	return netip.AddrFrom4([4]byte{byte(n >> 24), byte(n >> 16), byte(n >> 8), byte(n)}), true
}

// parseCNumber parses an unsigned 32-bit number as C and Go do: 0x hex, 0o
// octal, 0b binary, a leading 0 for octal, otherwise decimal.
func parseCNumber(text string) (uint64, bool) {
	if text == "" || !underscoresOK(text) {
		return 0, false
	}
	digits, base := text, 10
	if text[0] == '0' {
		prefix := ""
		if len(text) >= 2 {
			prefix = strings.ToLower(text[1:2])
		}
		if len(text) >= 3 && (prefix == "b" || prefix == "o" || prefix == "x") {
			digits = text[2:]
			base = map[string]int{"b": 2, "o": 8, "x": 16}[prefix]
		} else {
			digits, base = text[1:], 8
		}
	}
	digits = strings.ReplaceAll(digits, "_", "")
	if digits == "" {
		return 0, true
	}
	allowed := "0123456789abcdef"[:base]
	for _, c := range strings.ToLower(digits) {
		if !strings.ContainsRune(allowed, c) {
			return 0, false
		}
	}
	v, err := strconv.ParseUint(digits, base, 64)
	if err != nil || v > 0xFFFFFFFF {
		return 0, false
	}
	return v, true
}

// underscoresOK: underscores must sit between digits, or after a prefix.
func underscoresOK(text string) bool {
	if !strings.Contains(text, "_") {
		return true
	}
	saw, i, isHexNum := '^', 0, false
	if len(text) >= 2 && text[0] == '0' && strings.ContainsRune("box", rune(strings.ToLower(text[1:2])[0])) {
		i, saw, isHexNum = 2, '0', strings.ToLower(text[1:2]) == "x"
	}
	for _, c := range text[i:] {
		lc := c | 0x20
		switch {
		case ('0' <= c && c <= '9') || (isHexNum && 'a' <= lc && lc <= 'f'):
			saw = '0'
		case c == '_':
			if saw != '0' {
				return false
			}
			saw = '_'
		case saw == '_':
			return false
		default:
			saw = '!'
		}
	}
	return saw != '_'
}

func internalAddress(addr netip.Addr) bool {
	addr = addr.WithZone("")
	if addr.Is6() {
		if addr.Is4In6() {
			addr = addr.Unmap()
		} else {
			for _, network := range embeddedIPv4Networks {
				if network.Contains(addr) {
					b := addr.As16()
					addr = netip.AddrFrom4([4]byte{b[12], b[13], b[14], b[15]})
					break
				}
			}
		}
	}
	for _, network := range internalNetworks {
		if network.Addr().Is4() == addr.Is4() && network.Contains(addr) {
			return true
		}
	}
	return false
}

// iriToURI percent-encodes a Location as Werkzeug sends it: non-ASCII as
// UTF-8 escapes, plus ASCII characters outside each part's safe set.
func iriToURI(location string) string {
	rest, fragment, hasFragment := strings.Cut(location, "#")
	rest, query, hasQuery := strings.Cut(rest, "?")
	prefix := ""
	if parts, err := urlsplit(rest); err == nil && (parts.scheme != "" || parts.netloc != "") {
		// keep scheme://netloc as is; quote only what follows
		idx := 0
		if parts.scheme != "" {
			idx = len(parts.scheme) + 1
		}
		if strings.HasPrefix(rest[idx:], "//") {
			idx += 2 + len(parts.netloc)
		}
		prefix, rest = encodeNonASCII(rest[:idx]), rest[idx:]
	}
	out := prefix + uriQuote(rest, "%!$&'()*+,/:;=@")
	if hasQuery {
		out += "?" + uriQuote(query, "%!$&'()*+,/:;=?@")
	}
	if hasFragment {
		out += "#" + uriQuote(fragment, "%!#$&'()*+,/:;=?@")
	}
	return out
}

func uriQuote(s, safe string) string {
	var b strings.Builder
	for i := 0; i < len(s); i++ {
		c := s[i]
		if c < 0x80 && (('a' <= c && c <= 'z') || ('A' <= c && c <= 'Z') ||
			('0' <= c && c <= '9') || strings.IndexByte("_.-~", c) >= 0 ||
			strings.IndexByte(safe, c) >= 0) {
			b.WriteByte(c)
		} else {
			b.WriteString("%" + strings.ToUpper(hexByte(c)))
		}
	}
	return b.String()
}

func encodeNonASCII(s string) string {
	var b strings.Builder
	for i := 0; i < len(s); i++ {
		if s[i] >= 0x80 {
			b.WriteString("%" + strings.ToUpper(hexByte(s[i])))
		} else {
			b.WriteByte(s[i])
		}
	}
	return b.String()
}
