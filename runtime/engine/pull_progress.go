package main

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"sync"
	"time"

	v1 "github.com/google/go-containerregistry/pkg/v1"
)

// Layer downloads run concurrently. Serialize their updates onto the request's
// NDJSON stream and keep the number of UI updates independent of buffer size.
type pullProgress struct {
	w              http.ResponseWriter
	ctx            context.Context
	mu             sync.Mutex
	status         string
	current, total int64
	last           time.Time
}

func (p *pullProgress) phase(status string, total int64) {
	if p == nil {
		return
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	p.status, p.current, p.total = status, 0, total
	p.flush()
}

func (p *pullProgress) advance(n int) {
	if p == nil || n == 0 {
		return
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	p.current += int64(n)
	if time.Since(p.last) >= 200*time.Millisecond || p.current == p.total {
		p.flush()
	}
}

func (p *pullProgress) flush() {
	json.NewEncoder(p.w).Encode(object{"status": p.status, "progressDetail": object{"current": p.current, "total": p.total}})
	http.NewResponseController(p.w).Flush()
	p.last = time.Now()
}

type progressImage struct {
	v1.Image
	progress *pullProgress
}

func (img progressImage) Layers() ([]v1.Layer, error) {
	layers, err := img.Image.Layers()
	if err != nil {
		return nil, err
	}
	wrapped := make([]v1.Layer, len(layers))
	for i, layer := range layers {
		wrapped[i] = progressLayer{layer, img.progress}
	}
	return wrapped, nil
}

type progressLayer struct {
	v1.Layer
	progress *pullProgress
}

func (l progressLayer) Compressed() (io.ReadCloser, error) {
	r, err := l.Layer.Compressed()
	if err != nil {
		return nil, err
	}
	return &pullReader{r, l.progress.ctx, l.progress}, nil
}

type pullReader struct {
	io.ReadCloser
	ctx      context.Context
	progress *pullProgress
}

func (r *pullReader) Read(buf []byte) (int, error) {
	if err := r.ctx.Err(); err != nil {
		return 0, err
	}
	n, err := r.ReadCloser.Read(buf)
	r.progress.advance(n)
	return n, err
}
