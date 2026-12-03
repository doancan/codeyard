package main

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"
)

type searchResult struct {
	Name        string `json:"name"`
	Description string `json:"description"`
	Stars       int    `json:"star_count"`
	Official    bool   `json:"is_official"`
	Automated   bool   `json:"is_automated"`
}

func searchImages(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	term := strings.TrimSpace(q.Get("term"))
	host, repo, qualified := strings.Cut(term, "/")
	if qualified && (strings.ContainsAny(host, ".:") || host == "localhost") {
		if host != "docker.io" && host != "index.docker.io" {
			problem(w, 400, "image search supports public Docker Hub repositories")
			return
		}
		term = repo
	}
	term = strings.TrimPrefix(term, "library/")
	if term == "" {
		problem(w, 400, "missing image search term")
		return
	}
	limit := 25
	if q.Get("limit") != "" {
		n, err := strconv.Atoi(q.Get("limit"))
		if err != nil || n < 0 || n > 100 {
			problem(w, 400, "image search limit must be between 1 and 100 (0 uses the default)")
			return
		}
		if n > 0 {
			limit = n
		}
	}
	filters, err := parseFilters(q.Get("filters"))
	if err != nil {
		problem(w, 400, err)
		return
	}
	var official, automated bool
	minStars := 0
	for key, values := range filters {
		switch key {
		case "stars":
			for _, v := range values {
				n, err := strconv.Atoi(v)
				if err != nil {
					problem(w, 400, "stars filter requires a number")
					return
				}
				minStars = max(minStars, n)
			}
		case "is-official", "is-automated":
			if len(values) != 1 {
				problem(w, 400, key+" requires one boolean value")
				return
			}
			value, err := strconv.ParseBool(values[0])
			if err != nil {
				problem(w, 400, err)
				return
			}
			if key == "is-official" {
				official = value
			} else {
				automated = value
			}
		default:
			problem(w, 400, "unknown search filter "+key)
			return
		}
	}
	results := []searchResult{}
	if automated {
		reply(w, 200, results)
		return
	}
	params := url.Values{"q": {term}, "n": {strconv.Itoa(limit)}}
	req, err := http.NewRequestWithContext(r.Context(), http.MethodGet, "https://index.docker.io/v1/search?"+params.Encode(), nil)
	if err != nil {
		problem(w, 500, err)
		return
	}
	client := http.Client{Timeout: 30 * time.Second}
	resp, err := client.Do(req)
	if err != nil {
		problem(w, 502, err)
		return
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		problem(w, 502, fmt.Sprintf("Docker Hub search returned %s", resp.Status))
		return
	}
	var page struct{ Results []searchResult }
	if err := json.NewDecoder(io.LimitReader(resp.Body, 4<<20)).Decode(&page); err != nil {
		problem(w, 502, err)
		return
	}
	for _, result := range page.Results {
		if result.Stars < minStars || (filters["is-official"] != nil && result.Official != official) {
			continue
		}
		result.Automated = false
		results = append(results, result)
	}
	reply(w, 200, results)
}
