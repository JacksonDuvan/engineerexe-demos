package main

import (
	"strings"
	"unicode/utf8"
)

// pair is one key/value of an ordered multi-valued mapping, like Werkzeug's
// MultiDict entries.
type pair struct {
	Key   string
	Value string
}

// multiDict keeps every key/value pair in the order it arrived.
type multiDict []pair

// Has reports whether key is present (case-sensitive).
func (m multiDict) Has(key string) bool {
	for _, p := range m {
		if p.Key == key {
			return true
		}
	}
	return false
}

// Get returns the first value of key, or "" if it is absent.
func (m multiDict) Get(key string) string {
	v, _ := m.Lookup(key)
	return v
}

// Lookup returns the first value of key and whether it was found.
func (m multiDict) Lookup(key string) (string, bool) {
	for _, p := range m {
		if p.Key == key {
			return p.Value, true
		}
	}
	return "", false
}

// GetAll returns every value of key in order.
func (m multiDict) GetAll(key string) []string {
	var out []string
	for _, p := range m {
		if p.Key == key {
			out = append(out, p.Value)
		}
	}
	return out
}

// Keys returns each distinct key once, in first-seen order.
func (m multiDict) Keys() []string {
	seen := map[string]bool{}
	var out []string
	for _, p := range m {
		if !seen[p.Key] {
			seen[p.Key] = true
			out = append(out, p.Key)
		}
	}
	return out
}

// FirstValues is dict(multi.items()): each key with its first value, keys in
// first-seen order.
func (m multiDict) FirstValues() multiDict {
	var out multiDict
	for _, k := range m.Keys() {
		out = append(out, pair{k, m.Get(k)})
	}
	return out
}

// Semiflatten turns the pairs into a JSON object: a key with one value maps
// to that value, a key with several to the list of them.
func (m multiDict) Semiflatten() map[string]any {
	out := map[string]any{}
	for _, k := range m.Keys() {
		vals := m.GetAll(k)
		if len(vals) == 1 {
			out[k] = vals[0]
		} else {
			out[k] = vals
		}
	}
	return out
}

// ciGet is CaseInsensitiveDict.__getitem__ over dict(items): the first key
// that matches case-insensitively, with that key's first value.
func (m multiDict) ciGet(key string) (string, bool) {
	lk := strings.ToLower(key)
	for _, k := range m.Keys() {
		if strings.ToLower(k) == lk {
			return m.Get(k), true
		}
	}
	return "", false
}

// parseQSL parses a query string the way Python's urllib.parse.parse_qsl
// does with keep_blank_values=True: pairs split on "&" only, "+" is a space,
// invalid percent escapes are kept as they are, and the bytes are decoded as
// UTF-8 with replacement characters.
func parseQSL(qs string) multiDict {
	var out multiDict
	for _, field := range strings.Split(qs, "&") {
		if field == "" {
			continue
		}
		k, v, _ := strings.Cut(field, "=")
		out = append(out, pair{pyUnquotePlus(k), pyUnquotePlus(v)})
	}
	return out
}

func pyUnquotePlus(s string) string {
	return pyUnquote(strings.ReplaceAll(s, "+", " "))
}

// pyUnquote decodes %XX escapes, leaving malformed ones untouched.
func pyUnquote(s string) string {
	if !strings.Contains(s, "%") {
		return toValidUTF8(s)
	}
	buf := make([]byte, 0, len(s))
	for i := 0; i < len(s); i++ {
		if s[i] == '%' && i+2 < len(s) && isHex(s[i+1]) && isHex(s[i+2]) {
			buf = append(buf, unhex(s[i+1])<<4|unhex(s[i+2]))
			i += 2
			continue
		}
		buf = append(buf, s[i])
	}
	return toValidUTF8(string(buf))
}

func toValidUTF8(s string) string {
	if utf8.ValidString(s) {
		return s
	}
	return strings.ToValidUTF8(s, "�")
}

func isHex(c byte) bool {
	return ('0' <= c && c <= '9') || ('a' <= c && c <= 'f') || ('A' <= c && c <= 'F')
}

func unhex(c byte) byte {
	switch {
	case '0' <= c && c <= '9':
		return c - '0'
	case 'a' <= c && c <= 'f':
		return c - 'a' + 10
	default:
		return c - 'A' + 10
	}
}
