package main

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http/httptest"
	"strconv"
	"testing"
)

func TestEventHistoryBoundAndLabelSnapshot(t *testing.T) {
	e := new(engine)
	labels := map[string]string{}
	c := &container{ID: "cid", Spec: spec{Image: "example:test", Labels: labels}}
	for n := 0; n < 300; n++ {
		labels["index"] = strconv.Itoa(n)
		e.emit(c, "start")
	}
	labels["index"] = "changed"
	w := httptest.NewRecorder()
	e.streamEvents(w, httptest.NewRequest("GET", "/events?since=0&until=1", nil))
	if w.Code != 200 || w.Body.Len() != 0 {
		t.Fatalf("unexpected history before first event: %d %s", w.Code, w.Body)
	}
	// Include a cutoff with nanosecond precision at the last event.
	end := e.events.history[(e.events.count-1)%256]
	w = httptest.NewRecorder()
	stamp := strconv.FormatInt(end.Time, 10) + "." + fmt.Sprintf("%09d", end.TimeNano%1e9)
	e.streamEvents(w, httptest.NewRequest("GET", "/events?since=0&until="+stamp, nil))
	dec := json.NewDecoder(w.Body)
	for n := 44; n < 300; n++ {
		var ev engineEvent
		if err := dec.Decode(&ev); err != nil || ev.Actor.Attributes["index"] != strconv.Itoa(n) {
			t.Fatalf("event %d: %v %v", n, ev, err)
		}
	}
	if err := dec.Decode(&engineEvent{}); err != io.EOF {
		t.Fatalf("unexpected trailing event: %v", err)
	}
}
