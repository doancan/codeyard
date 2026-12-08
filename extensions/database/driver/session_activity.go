package main

import (
	"context"
	"database/sql"
	"errors"
	"fmt"

	"github.com/go-sql-driver/mysql"
)

const sessionActivityLimit = 100

const postgresSessionActivity = `SELECT
    a.pid AS "Session ID", a.state AS "State",
    CASE WHEN a.state_change IS NOT NULL THEN
      GREATEST(0, floor(EXTRACT(EPOCH FROM (pg_catalog.statement_timestamp() - a.state_change))))::bigint
    END AS "State age (s)",
    CASE WHEN a.wait_event IS NOT NULL THEN a.wait_event_type || ': ' || a.wait_event END AS "Wait / stage"
  FROM pg_catalog.pg_stat_activity AS a
  WHERE a.datid = (SELECT oid FROM pg_catalog.pg_database WHERE datname = pg_catalog.current_database())
    AND a.usesysid = (SELECT oid FROM pg_catalog.pg_roles WHERE rolname = SESSION_USER)
    AND a.pid <> pg_catalog.pg_backend_pid()
    AND a.backend_type = 'client backend'
  ORDER BY CASE
      WHEN a.state = 'active' THEN 0
      WHEN a.state IN ('idle in transaction', 'idle in transaction (aborted)') THEN 1
      ELSE 2
    END, a.state_change ASC NULLS LAST, a.pid`

// PROCESSLIST identifies sessions by login username, not the grant account's host pattern.
// Only the four displayed fields are projected and the schema names below are fixed.
const mysqlSessionActivity = "SELECT p.ID AS `Session ID`, p.COMMAND AS `State`, " +
	"GREATEST(0, p.TIME) AS `State age (s)`, NULLIF(p.STATE, '') AS `Wait / stage` " +
	"FROM %s.PROCESSLIST AS p WHERE p.ID <> CONNECTION_ID() " +
	"AND CAST(p.USER AS BINARY) = CAST(? AS BINARY) " +
	"AND CAST(p.DB AS BINARY) = CAST(DATABASE() AS BINARY) " +
	"ORDER BY (p.COMMAND = 'Sleep') ASC, p.TIME DESC, p.ID"

func readSessionActivity(ctx context.Context, db *sql.DB, config source) (*grid, error) {
	ctx, cancel := context.WithTimeout(ctx, operationTimeout("session-activity"))
	defer cancel()
	tx, err := db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	limit := fmt.Sprintf(" LIMIT %d", sessionActivityLimit+1)
	if config.Engine == "postgres" {
		return readGrid(ctx, tx, sessionActivityLimit, postgresSessionActivity+limit)
	}

	var performanceSchema bool
	if err := tx.QueryRowContext(ctx, "SELECT @@performance_schema").Scan(&performanceSchema); err != nil {
		return nil, err
	}
	if performanceSchema {
		result, err := readGrid(ctx, tx, sessionActivityLimit, fmt.Sprintf(mysqlSessionActivity, "performance_schema")+limit, config.User)
		if err == nil {
			return result, nil
		}
		if !canFallbackSessionActivity(err) {
			return nil, err
		}
	}
	return readGrid(ctx, tx, sessionActivityLimit, fmt.Sprintf(mysqlSessionActivity, "information_schema")+limit, config.User)
}

func canFallbackSessionActivity(err error) bool {
	var serverError *mysql.MySQLError
	if !errors.As(err, &serverError) {
		return false
	}
	switch serverError.Number {
	case 1044, 1109, 1142, 1146: // schema/table access denied or table unavailable
		return true
	default:
		return false
	}
}
