package main

import (
	"context"
	"errors"
	"strings"
)

const objectSearchPageSize = 100
const objectSearchQueryLimit = 1024

type objectSearch struct {
	Query  string  `json:"query"`
	Schema *string `json:"schema,omitempty"`
	After  *object `json:"after,omitempty"`
}

func searchObjects(ctx context.Context, db queryer, engine string, search objectSearch) ([]object, bool, error) {
	if len(search.Query) > objectSearchQueryLimit || strings.IndexByte(search.Query, 0) >= 0 {
		return nil, false, errors.New("Object search supports up to 1,024 bytes without NUL characters.")
	}
	binds := dataBindings{engine: engine}
	schemaKey := objectSortKey(engine, "object_schema")
	nameKey := objectSortKey(engine, "object_name")
	var clauses []string
	if search.Schema != nil {
		if strings.IndexByte(*search.Schema, 0) >= 0 {
			return nil, false, errors.New("The schema contains a NUL character.")
		}
		clauses = append(clauses, schemaKey+" = "+objectSortKey(engine, binds.add(*search.Schema)))
	}
	if search.Query != "" {
		qualified, kind := objectSearchText(engine, &binds, search.Query)
		clauses = append(clauses, "("+qualified+" OR "+kind+")")
	}
	if cursor := search.After; cursor != nil {
		if cursor.Name == "" || strings.IndexByte(cursor.Name, 0) >= 0 || strings.IndexByte(cursor.Schema, 0) >= 0 ||
			search.Schema != nil && cursor.Schema != *search.Schema {
			return nil, false, errors.New("The object search cursor is invalid for this schema.")
		}
		schemaBound := objectSortKey(engine, binds.add(cursor.Schema))
		nameBound := objectSortKey(engine, binds.add(cursor.Name))
		clauses = append(clauses, "("+schemaKey+", "+nameKey+") > ("+schemaBound+", "+nameBound+")")
	}
	statement := "SELECT object_schema, object_name, object_kind FROM (" + objectListSource(engine) + ") AS candidate"
	if len(clauses) != 0 {
		statement += " WHERE " + strings.Join(clauses, " AND ")
	}
	statement += " ORDER BY " + schemaKey + ", " + nameKey
	return readObjects(ctx, db, statement, objectSearchPageSize, binds.args...)
}

func objectSortKey(engine, sql string) string {
	switch engine {
	case "postgres":
		return "CAST(" + sql + ` AS text) COLLATE "C"`
	case "mysql":
		return "CAST(" + sql + " AS BINARY)"
	default:
		return sql + " COLLATE BINARY"
	}
}

func objectSearchText(engine string, binds *dataBindings, term string) (string, string) {
	switch engine {
	case "postgres":
		return `strpos(lower(object_schema || '.' || object_name) COLLATE "C",lower(` + binds.add(term) + "))>0",
			`strpos(lower(object_kind) COLLATE "C",lower(` + binds.add(term) + "))>0"
	case "mysql":
		return "locate(CAST(lower(CONVERT(" + binds.add(term) + " USING utf8mb4)) AS BINARY),CAST(lower(CONCAT(object_schema,'.',object_name)) AS BINARY))>0",
			"locate(CAST(lower(CONVERT(" + binds.add(term) + " USING utf8mb4)) AS BINARY),CAST(lower(object_kind) AS BINARY))>0"
	default:
		return "instr(lower(object_name),lower(" + binds.add(term) + "))>0",
			"instr(lower(object_kind),lower(" + binds.add(term) + "))>0"
	}
}
