package main

import (
	"database/sql"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestSQLitePreviewUsesRuntimeStorageTypes(t *testing.T) {
	dir := t.TempDir()
	t.Chdir(dir)
	path := filepath.Join(dir, "storage.db")
	db, err := sql.Open("sqlite3", path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if _, err := db.Exec(`CREATE TABLE stored (
		id INTEGER PRIMARY KEY, mixed TEXT, declared_blob BLOB, malformed TEXT, note TEXT, optional TEXT
	);
	INSERT INTO stored VALUES (1, x'FF0042', 'text in a BLOB column', CAST(x'41FF42' AS TEXT), 'İstanbul', NULL);`); err != nil {
		t.Fatal(err)
	}
	testSource := source{Engine: "sqlite", Path: path}
	wantStored := []value{
		{Kind: "text", Text: "1"},
		{Kind: "blob", Text: "ff0042"},
		{Kind: "text", Text: "text in a BLOB column"},
		{Kind: "truncated", Text: "A�B…"},
		{Kind: "text", Text: "İstanbul"},
		{Kind: "null"},
	}
	expressions := `SELECT x'FF0042' AS payload, zeroblob(65) AS long_payload, x'' AS empty_payload, CAST(x'41FF42' AS TEXT) AS malformed`
	wantExpressions := []value{
		{Kind: "blob", Text: "ff0042"},
		{Kind: "blob", Text: strings.Repeat("00", 64) + "…"},
		{Kind: "blob"},
		{Kind: "truncated", Text: "A�B…"},
	}
	for _, test := range []struct {
		name string
		req  request
		want []value
	}{
		{"Data", request{Source: testSource, Operation: "data", Object: object{Name: "stored", Kind: "table"}}, wantStored},
		{"Run", request{Source: testSource, Operation: "query", SQL: expressions}, wantExpressions},
		{"Bound Run", request{
			Source: testSource, Operation: "query", SQL: expressions + " WHERE {{key}} = 1",
			Parameters: map[string]queryParameter{"key": {Kind: "integer", Text: "1"}},
		}, wantExpressions},
	} {
		t.Run(test.name, func(t *testing.T) {
			result := assertExecute(t, test.req).Grid
			if result == nil || len(result.Rows) != 1 || !slices.Equal(result.Rows[0], test.want) {
				t.Fatalf("grid = %+v, want exact row %+v", result, test.want)
			}
		})
	}
}
