package main

import (
	"bufio"
	"context"
	"io"
	"time"

	"codeyard/runtime/shared"
)

// Attach can arrive before start. Pin each attachment to its pipe so it cannot
// send data to a new instance of the workload after a restart.
type workloadPipe struct {
	id     string
	reader *io.PipeReader
	writer *io.PipeWriter
	ctx    context.Context
	cancel context.CancelFunc
}

func (c *container) inputPipe() *workloadPipe {
	if c.input == nil {
		r, w := io.Pipe()
		ctx, cancel := context.WithCancel(context.Background())
		c.input = &workloadPipe{id: makeID(), reader: r, writer: w, ctx: ctx, cancel: cancel}
	}
	return c.input
}

func (c *container) closeInput() {
	if c.input != nil {
		c.input.cancel()
		c.input.reader.Close()
		c.input.writer.Close()
		c.input = nil
	}
}

func (p *workloadPipe) relay(socket string) {
	defer p.reader.Close()
	request := shared.Request{AttachInput: true, StdinID: p.id}
	for p.ctx.Err() == nil {
		conn, err := dialGuestPort(p.ctx, socket, request)
		if err == nil {
			defer conn.Close()
			stop := context.AfterFunc(p.ctx, func() { conn.Close() })
			defer stop()
			execInput(bufio.NewReader(p.reader), conn)
			return
		}
		select {
		case <-p.ctx.Done():
			return
		case <-time.After(50 * time.Millisecond):
		}
	}
}
