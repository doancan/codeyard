#!/usr/bin/env python3
"""Verify a native companion against a private SQL Server 2022 container."""

import argparse
import base64
import csv
from decimal import Decimal
import hashlib
import io
import json
import os
from pathlib import Path
import re
import secrets
import select
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import uuid


IMAGE = ("mcr.microsoft.com/mssql/server:2022-CU27-GDR2-ubuntu-22.04"
         "@sha256:11927f5edc5122658e90b3a80ee36e8aef779310bf771415c1d89271859c73fd")
PROTOCOL = 32
BANNER = f"codeyard-database-driver native-protocol={PROTOCOL}\n".encode()
EXPORT_MAGIC = b"CYDBEXP1"
EXPORT_TEXT = ('çağrı 東京, "quoted"\n' * 40) + "complete tail"
EXPORT_BINARY = b"=" + bytes(range(256))
EXPORT_DECIMAL = "1234567890123456789012.123456"
EXPORT_BIGINT = 9223372036854775807
PREDICATE_TEXT = "O'Reilly çağrı; --"
PARAMETER_MARKER = "{{literal_only}}"
PARAMETER_TEXT = "O'Reilly çağrı; -- {{bound_text}}"
GUID_FIRST = "6F9619FF-8B86-D011-B42D-00C04FC964FF"
GUID_SECOND = "6F9619FF-8B86-D011-B42D-00C04FC964FA"
DECIMAL_PREDICATE_FIRST = "123456789012345678901234567890.12345678"
DECIMAL_PREDICATE_NEXT = "123456789012345678901234567890.12345679"
TEXT_EDIT_INITIAL = "başlangıç "
TEXT_EDIT_APPROVED = "İzmir 🚀  "
DECIMAL_EDIT_INITIAL = "123456789012345678901234567890.12345678"
DECIMAL_EDIT_APPROVED = "-123456789012345678901234567890.00000001"
BATCH_EDIT_EXTRAS = ("aux_a", "aux_b", "aux_c", "aux_d", "aux_e")

# Private mount propagation and an in-namespace writable /etc keep the real
# machine policy path untouched. The native companion runs as the runner user.
POLICY_NAMESPACE = r"""
[ ! -e /etc/codeyard ] && [ ! -L /etc/codeyard ] || {
    echo 'Refusing to shadow an existing Codeyard machine scope.' >&2
    exit 1
}
workspace=$1
policy=$2
uid=$3
gid=$4
supplemental=$5
shift 5
[ -d "$workspace" ] && [ ! -L "$workspace" ]
/usr/bin/mount -t tmpfs -o mode=0700,nosuid,nodev,noexec,size=8m tmpfs "$workspace"
/usr/bin/mkdir -m 0755 "$workspace/upper"
/usr/bin/mkdir -m 0700 "$workspace/work"
/usr/bin/mount -t overlay -o "lowerdir=/etc,upperdir=$workspace/upper,workdir=$workspace/work" overlay /etc
/usr/bin/install -d -m 0755 -o root -g root /etc/codeyard
/usr/bin/install -m 0644 -o root -g root "$policy" /etc/codeyard/database-policy.json
[ ! -e /etc/codeyard/database-audit-delivery.json ] && [ ! -L /etc/codeyard/database-audit-delivery.json ]
unset CODEYARD_DATABASE_POLICY CODEYARD_TEST_AUDIT_WRITE_CONTROL CODEYARD_TEST_AUDIT_RECEIVER_CONFIG
if [ -n "$supplemental" ]; then
    export CODEYARD_DATABASE_POLICY="$supplemental"
fi
exec /usr/bin/setpriv --reuid "$uid" --regid "$gid" --init-groups --no-new-privs "$@"
"""


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def advanced_once(counter, next_counter):
    """Whether an edit of one row advanced the database row version counter once as far as SQL Server shows.

    One UPDATE takes one or two row versions: the storage engine can modify the row in two steps (measured on SQL Server 2022 with
    one execution of the statement each: an empty string, a numeric(9,2) value and two columns set to NULL took two, others one),
    so the counter is not an exact count of updates. What the callers check exactly is the data, the untouched neighbor, the
    version of the edited row (it is the counter) and that a replay advances nothing."""
    return counter < next_counter <= counter + 2


def run(args, *, timeout=30, **kwargs):
    try:
        return subprocess.run(args, check=True, capture_output=True, timeout=timeout, **kwargs).stdout
    except subprocess.CalledProcessError as error:
        # The command's own explanation (a missing image, a refused mount) is what the log needs.
        stderr = (error.stderr or b"").decode(errors="replace").strip()
        if stderr:
            print(f"{args[0]} {args[1] if len(args) > 1 else ''} failed: {stderr[-2000:]}", file=sys.stderr)
        raise


def private_json(path, content):
    with open(path, "x", encoding="utf-8", opener=lambda name, flags: os.open(name, flags, 0o600)) as target:
        json.dump(content, target)
    return path


def file_sha256(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as file:
        for chunk in iter(lambda: file.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_policy(path, port, classification):
    return private_json(path, {
        "version": 2, "allowed_write_environments": ["staging", "development"],
        "endpoints": [{"engine": "sqlserver", "host": "127.0.0.1", "port": port, "database": "codeyard_fixture",
                       "environment": classification}],
    })


def policy_command(overlay, policy, command, *, supplemental=None):
    return ["sudo", "-n", "/usr/bin/unshare", "--mount", "--propagation", "private",
            "/bin/sh", "-eu", "-c", POLICY_NAMESPACE, "codeyard-policy-fixture",
            str(overlay), str(policy), str(os.getuid()), str(os.getgid()),
            str(supplemental) if supplemental is not None else "", *command]


def credentials(folder):
    def openssl(*args):
        run(["openssl", *args], cwd=folder)

    for name in ("ca", "other-ca"):
        openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
                "-subj", "/CN=Codeyard SQL Server fixture CA",
                "-addext", "basicConstraints=critical,CA:TRUE",
                "-addext", "keyUsage=critical,keyCertSign,cRLSign",
                "-keyout", f"{name}.key", "-out", f"{name}.pem")
    (folder / "server.ext").write_text(
        "subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\n"
        "keyUsage=critical,digitalSignature,keyEncipherment\n", encoding="ascii")
    for directory, authority in (("active-tls", "ca"), ("next-tls", "other-ca")):
        (folder / directory).mkdir(mode=0o755 if directory == "active-tls" else 0o700)
        openssl("req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=127.0.0.1",
                "-keyout", f"{directory}/server.key", "-out", f"{authority}-server.csr")
        openssl("x509", "-req", "-days", "2", "-sha256", "-in", f"{authority}-server.csr",
                "-CA", f"{authority}.pem", "-CAkey", f"{authority}.key", "-CAcreateserial", "-extfile", "server.ext",
                "-out", f"{directory}/server.pem")
        # The nonroot container reads these files through a read-only mount;
        # the private outer scratch directory protects the keys on the host.
        for leaf in ("server.pem", "server.key"):
            (folder / directory / leaf).chmod(0o444)
    (folder / "mssql.conf").write_text(
        "[network]\ntlscert = /etc/codeyard-fixture-tls/server.pem\ntlskey = /etc/codeyard-fixture-tls/server.key\n"
        "tlsprotocols = 1.2\nforceencryption = 1\n", encoding="ascii")
    (folder / "mssql.conf").chmod(0o444)


def setup_database(container, admin_password, reader_password, writer_password=None):
    tools = ["/opt/mssql-tools18/bin/sqlcmd", "/opt/mssql-tools/bin/sqlcmd"]
    sqlcmd = ["docker", "exec", "-i", "-e", "SQLCMDPASSWORD", container, None,
              "-b", "-C", "-S", "127.0.0.1,1433", "-U", "sa", "-l", "3", "-f", "65001"]
    environment = {**os.environ, "SQLCMDPASSWORD": admin_password}
    deadline = time.monotonic() + 100
    while time.monotonic() < deadline:
        for tool in tools:
            sqlcmd[6] = tool
            try:
                result = subprocess.run(sqlcmd, input=b"SET NOCOUNT ON; SELECT 'codeyard_fixture_ready';\nGO\n",
                                        capture_output=True, env=environment, timeout=8)
            except subprocess.TimeoutExpired:
                continue
            if result.returncode == 0 and b"codeyard_fixture_ready" in result.stdout.split():
                sql = f"""
CREATE DATABASE codeyard_fixture;
GO
CREATE LOGIN codeyard_reader WITH PASSWORD='{reader_password}', CHECK_POLICY=OFF, DEFAULT_DATABASE=codeyard_fixture;
GO
USE codeyard_fixture;
CREATE USER codeyard_reader FOR LOGIN codeyard_reader;
GO
CREATE SCHEMA fixture;
GO
CREATE SCHEMA [odd.schema];
GO
CREATE SCHEMA [er.links];
GO
CREATE TABLE [er.links].[parent]]table](id int NOT NULL, tenant_id int NOT NULL, PRIMARY KEY(tenant_id,id));
CREATE TABLE [er.links].private_parent(id int PRIMARY KEY);
CREATE TABLE [er.links].partial_parent(id int NOT NULL, tenant_id int NOT NULL, PRIMARY KEY(tenant_id,id));
CREATE TABLE fixture.er_focal(
    id int NOT NULL, tenant_id int NOT NULL, parent_id int NULL, parent_tenant int NULL,
    previous_id int NULL, previous_tenant int NULL, private_ref int NULL, partial_id int NULL, partial_tenant int NULL,
    PRIMARY KEY(tenant_id,id),
    CONSTRAINT fk_er_focal_parent FOREIGN KEY(parent_tenant,parent_id) REFERENCES [er.links].[parent]]table](tenant_id,id) ON UPDATE CASCADE,
    CONSTRAINT fk_er_focal_self FOREIGN KEY(previous_tenant,previous_id) REFERENCES fixture.er_focal(tenant_id,id),
    CONSTRAINT fk_er_focal_private FOREIGN KEY(private_ref) REFERENCES [er.links].private_parent(id),
    CONSTRAINT fk_er_focal_partial FOREIGN KEY(partial_tenant,partial_id) REFERENCES [er.links].partial_parent(tenant_id,id)
);
CREATE TABLE [er.links].child_table(
    id int PRIMARY KEY, focal_id int NOT NULL, focal_tenant int NOT NULL,
    CONSTRAINT fk_er_child_focal FOREIGN KEY(focal_tenant,focal_id) REFERENCES fixture.er_focal(tenant_id,id) ON DELETE CASCADE
);
CREATE TABLE [er.links].private_child(
    id int PRIMARY KEY, focal_id int NOT NULL, focal_tenant int NOT NULL,
    CONSTRAINT fk_er_private_child FOREIGN KEY(focal_tenant,focal_id) REFERENCES fixture.er_focal(tenant_id,id)
);
GRANT SELECT ON OBJECT::fixture.er_focal TO codeyard_reader;
GRANT SELECT ON OBJECT::[er.links].[parent]]table] TO codeyard_reader;
GRANT SELECT ON OBJECT::[er.links].child_table TO codeyard_reader;
GRANT SELECT (tenant_id) ON OBJECT::[er.links].partial_parent TO codeyard_reader;
CREATE TABLE fixture.events(id int PRIMARY KEY, label nvarchar(64) NOT NULL, score decimal(18,4) NOT NULL);
CREATE TABLE fixture.long_keys(external_id nvarchar(220) PRIMARY KEY NONCLUSTERED, ordinal int NOT NULL, details xml NULL);
CREATE UNIQUE CLUSTERED INDEX IX_long_keys_ordinal ON fixture.long_keys(ordinal DESC);
WITH numbers AS (SELECT 1 AS id UNION ALL SELECT id + 1 FROM numbers WHERE id < 61)
INSERT fixture.long_keys(external_id, ordinal)
SELECT REPLICATE(N'k',193) + RIGHT(N'000' + CONVERT(nvarchar(3),id),3), id FROM numbers
OPTION (MAXRECURSION 100);
CREATE TABLE fixture.many(id int PRIMARY KEY);
CREATE TABLE fixture.export_row_boundary(id int PRIMARY KEY);
CREATE TABLE fixture.predicates(
    id int PRIMARY KEY, amount bigint NULL, label nvarchar(64) NULL, small_code tinyint NOT NULL
);
INSERT fixture.predicates VALUES
    (1,-9223372036854775808,N'minimum',1),
    (2,-7,N'{PREDICATE_TEXT.replace("'", "''")}',2),
    (3,0,N'zero',3),
    (4,7,NULL,4),
    (5,9223372036854775807,N'maximum',5),
    (6,NULL,N'unknown amount',6),
    (7,2,N'{PREDICATE_TEXT.replace("'", "''")}',7);
CREATE TABLE fixture.parameter_rows(
    id int PRIMARY KEY, amount bigint NULL, label nvarchar(80) NULL, marker nvarchar(64) NOT NULL,
    flag bit NULL, single_value real NULL, double_value float(53) NULL
);
INSERT fixture.parameter_rows VALUES
    (1,-7,N'{PARAMETER_TEXT.replace("'", "''")}',N'{PARAMETER_MARKER}',1,1.5,2.25),
    (2,0,N'{PARAMETER_TEXT.replace("'", "''")}',N'{PARAMETER_MARKER}',0,-1.5,2.25),
    (3,7,N'other',N'{PARAMETER_MARKER}',1,NULL,4.25),
    (4,NULL,NULL,N'{PARAMETER_MARKER}',NULL,1.5,4.25),
    (5,-7,N'{PARAMETER_TEXT.replace("'", "''")}',N'plain',1,1.5,4.25),
    (6,-7,N'other',N'{PARAMETER_MARKER}',0,1.5,NULL);
CREATE TABLE fixture.temporal_predicates(
    id int PRIMARY KEY, calendar_day date NULL, observed_at datetime2(7) NULL
);
INSERT fixture.temporal_predicates VALUES
    (1,CONVERT(date,'2024-02-28',23),CONVERT(datetime2(7),'2024-02-28T23:59:59.9999999',126)),
    (2,CONVERT(date,'2024-02-29',23),CONVERT(datetime2(7),'2024-02-29T12:34:56.1234567',126)),
    (3,CONVERT(date,'2024-02-29',23),CONVERT(datetime2(7),'2024-02-29T12:34:56.1234568',126)),
    (4,CONVERT(date,'2024-03-01',23),CONVERT(datetime2(7),'2024-03-01T00:00:00',126)),
    (5,NULL,NULL);
CREATE TABLE fixture.guid_predicates(id int PRIMARY KEY, item_guid uniqueidentifier NULL);
INSERT fixture.guid_predicates VALUES (1,'{GUID_FIRST}'),(2,'{GUID_SECOND}'),(3,NULL);
CREATE TABLE fixture.decimal_predicates(id int PRIMARY KEY, exact_amount decimal(38,8) NULL, fixed_amount numeric(9,2) NULL);
INSERT fixture.decimal_predicates VALUES
    (1,{DECIMAL_PREDICATE_FIRST},1.20),
    (2,{DECIMAL_PREDICATE_NEXT},1.21),
    (3,-{DECIMAL_PREDICATE_FIRST},-1.20),
    (4,2.00000000,2.00),
    (5,NULL,NULL),
    (6,0.00000000,0.20);
CREATE TABLE fixture.exports(
    id int PRIMARY KEY, body nvarchar(max) NOT NULL, payload varbinary(max) NULL,
    exact_value decimal(28,6) NOT NULL, wide_id bigint NOT NULL, note nvarchar(32) NULL, flag bit NOT NULL
);
INSERT fixture.exports VALUES
    (1,N'{EXPORT_TEXT}',0x{EXPORT_BINARY.hex()},{EXPORT_DECIMAL},{EXPORT_BIGINT},NULL,1),
    (2,N'=1+2',NULL,-0.010000,-9223372036854775808,N'',0);
CREATE TABLE fixture.export_oversize(id int PRIMARY KEY, body nvarchar(max) NOT NULL);
INSERT fixture.export_oversize VALUES
    (1,REPLICATE(CONVERT(nvarchar(max),N'x'),270000));
CREATE TABLE fixture.group_key_prefix(id int PRIMARY KEY, body nvarchar(max) NOT NULL);
INSERT fixture.group_key_prefix VALUES
    (1,REPLICATE(N'x',220)+N'a'), (2,REPLICATE(N'x',220)+N'b'), (3,REPLICATE(N'x',220)+N'b');
CREATE TABLE fixture.parents(id int PRIMARY KEY);
CREATE TABLE fixture.metadata(
    id int IDENTITY(1,1) CONSTRAINT PK_metadata PRIMARY KEY,
    parent_id int NULL CONSTRAINT FK_metadata_parent REFERENCES fixture.parents(id),
    code nvarchar(16) NOT NULL CONSTRAINT DF_metadata_code DEFAULT (N'new'),
    quantity decimal(18,4) NOT NULL,
    doubled AS (quantity * 2)
);
CREATE INDEX IX_metadata_code ON fixture.metadata(code);
CREATE TABLE fixture.column_scope(
    id int PRIMARY KEY, public_note nvarchar(16), private_note nvarchar(16),
    visible_calc AS (LEN(private_note))
);
INSERT fixture.column_scope(id,public_note,private_note) VALUES (1,N'public',N'private'),(2,NULL,N'hidden');
CREATE INDEX IX_column_scope_private ON fixture.column_scope(private_note);
CREATE TABLE dbo.ungranted(id int PRIMARY KEY);
CREATE TABLE fixture.compare_source(id int NOT NULL, amount int NOT NULL, old_value nvarchar(32) NULL);
CREATE TABLE fixture.compare_target(
    id int NOT NULL, amount bigint NULL, new_value nvarchar(32) NULL,
    CONSTRAINT fk_compare_target_private FOREIGN KEY(id) REFERENCES dbo.ungranted(id)
);
GRANT SELECT ON OBJECT::fixture.compare_source TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.compare_target TO codeyard_reader;
CREATE TABLE [odd.schema].[literal]]table]([row]]id] int PRIMARY KEY, note nvarchar(32) NOT NULL);
INSERT [odd.schema].[literal]]table] VALUES (1,N'100%_ok'),(2,N'100XXok');
WITH numbers AS (SELECT 1 AS id UNION ALL SELECT id + 1 FROM numbers WHERE id < 61)
INSERT fixture.events
SELECT id, IIF(id = 1, N'çağrı', N'event'), id / 10.0 FROM numbers
OPTION (MAXRECURSION 100);
WITH numbers AS (SELECT 1 AS id UNION ALL SELECT id + 1 FROM numbers WHERE id < 205)
INSERT fixture.many SELECT id FROM numbers OPTION (MAXRECURSION 250);
WITH digits(n) AS (SELECT n FROM (VALUES (0),(1),(2),(3),(4),(5),(6),(7),(8),(9)) AS d(n))
INSERT fixture.export_row_boundary
SELECT 1+a.n+10*b.n+100*c.n+1000*d.n+10000*e.n
FROM digits AS a CROSS JOIN digits AS b CROSS JOIN digits AS c CROSS JOIN digits AS d CROSS JOIN digits AS e;
INSERT fixture.export_row_boundary VALUES (100001);
GRANT SELECT ON OBJECT::fixture.events TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.long_keys TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.many TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.export_row_boundary TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.predicates TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.parameter_rows TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.temporal_predicates TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.guid_predicates TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.decimal_predicates TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.exports TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.export_oversize TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.group_key_prefix TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.parents TO codeyard_reader;
GRANT SELECT, VIEW DEFINITION ON OBJECT::fixture.metadata TO codeyard_reader;
GRANT SELECT (id, public_note, visible_calc) ON OBJECT::fixture.column_scope TO codeyard_reader;
GRANT SELECT ON OBJECT::[odd.schema].[literal]]table] TO codeyard_reader;
GO
CREATE VIEW fixture.metadata_codes AS SELECT id, code FROM fixture.metadata;
GO
CREATE VIEW fixture.public_events AS SELECT id, label FROM fixture.events;
GO
GRANT SELECT, VIEW DEFINITION ON OBJECT::fixture.metadata_codes TO codeyard_reader;
GRANT SELECT ON OBJECT::fixture.public_events TO codeyard_reader;
GO
"""
                run(sqlcmd, input=sql.encode("utf-8"), env=environment)

                def command_for(user, password, database=None):
                    command = [*sqlcmd, "-h", "-1", "-W"]
                    command[command.index("-U") + 1] = user
                    if database is not None:
                        command.extend(["-d", database])
                    return command, {**os.environ, "SQLCMDPASSWORD": password}

                def execute(statement, user, password, *, timeout=30, database=None):
                    command, env = command_for(user, password, database)
                    return run(command, input=("SET NOCOUNT ON;\n" + statement).encode("utf-8"), timeout=timeout,
                               env=env)

                def start_holder():
                    command, env = command_for("sa", admin_password, "codeyard_fixture")
                    return subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                                            stderr=subprocess.DEVNULL, env=env)

                if writer_password is not None:
                    setup_row_edits(execute, admin_password, writer_password)
                return execute, start_holder
        time.sleep(1)
    raise RuntimeError("Disposable SQL Server did not become ready")


def setup_row_edits(execute, admin_password, writer_password):
    execute(f"""
CREATE LOGIN codeyard_writer WITH PASSWORD='{writer_password}', CHECK_POLICY=OFF, DEFAULT_DATABASE=codeyard_fixture;
GO
USE codeyard_fixture;
CREATE USER codeyard_writer FOR LOGIN codeyard_writer;
GO
GRANT VIEW DEFINITION TO codeyard_writer;
GRANT SELECT ON OBJECT::sys.sql_expression_dependencies TO codeyard_writer;
CREATE TABLE fixture.editable(
    id int PRIMARY KEY, rv rowversion NOT NULL, quantity int NULL, [qty]] --] int NOT NULL,
    drift_marker int NOT NULL, note nvarchar(32) NULL, payload varbinary(32) NOT NULL
);
INSERT fixture.editable (id, quantity, [qty]] --], drift_marker, note, payload) VALUES
    (1,10,20,30,NULL,0x00FF80A527), (2,40,50,60,N'unchanged',0x007FFF25);
GRANT SELECT ON OBJECT::fixture.editable TO codeyard_writer;
GRANT UPDATE (quantity, [qty]] --]) ON OBJECT::fixture.editable TO codeyard_writer;
GRANT SELECT ON OBJECT::fixture.editable TO codeyard_reader;
CREATE TABLE fixture.edit_trigger_witness(id int NOT NULL);
GRANT SELECT ON OBJECT::fixture.edit_trigger_witness TO codeyard_reader;
CREATE TABLE fixture.desktop_editable(id int PRIMARY KEY, quantity int NOT NULL, rv rowversion NOT NULL);
INSERT fixture.desktop_editable (id,quantity) VALUES (1,10), (2,20);
GRANT SELECT ON OBJECT::fixture.desktop_editable TO codeyard_writer;
GRANT UPDATE (quantity) ON OBJECT::fixture.desktop_editable TO codeyard_writer;
GRANT SELECT ON OBJECT::fixture.desktop_editable TO codeyard_reader;
CREATE TABLE fixture.text_editable(
    id int PRIMARY KEY, caption nvarchar(12) COLLATE Latin1_General_100_CI_AS_SC NULL,
    required_caption nvarchar(12) COLLATE Latin1_General_100_CI_AS_SC NOT NULL, rv rowversion NOT NULL
);
INSERT fixture.text_editable(id,caption,required_caption)
VALUES (1,N'{TEXT_EDIT_INITIAL}',N'required'),(2,N'untouched',N'neighbor');
GRANT SELECT ON OBJECT::fixture.text_editable TO codeyard_writer;
GRANT UPDATE (caption, required_caption) ON OBJECT::fixture.text_editable TO codeyard_writer;
GRANT SELECT ON OBJECT::fixture.text_editable TO codeyard_reader;
CREATE TABLE fixture.desktop_text_editable(
    id int PRIMARY KEY, caption nvarchar(12) COLLATE Latin1_General_100_CI_AS_SC NULL,
    required_caption nvarchar(12) COLLATE Latin1_General_100_CI_AS_SC NOT NULL, rv rowversion NOT NULL
);
INSERT fixture.desktop_text_editable(id,caption,required_caption)
VALUES (1,N'{TEXT_EDIT_INITIAL}',N'required'),(2,N'untouched',N'neighbor');
GRANT SELECT ON OBJECT::fixture.desktop_text_editable TO codeyard_writer;
GRANT UPDATE (caption, required_caption) ON OBJECT::fixture.desktop_text_editable TO codeyard_writer;
GRANT SELECT ON OBJECT::fixture.desktop_text_editable TO codeyard_reader;
CREATE TABLE fixture.decimal_editable(
    id int PRIMARY KEY, amount decimal(38,8) NULL, required_amount numeric(9,2) NOT NULL, rv rowversion NOT NULL
);
INSERT fixture.decimal_editable(id,amount,required_amount)
VALUES (1,{DECIMAL_EDIT_INITIAL},10.00),(2,20.00000000,20.00);
GRANT SELECT ON OBJECT::fixture.decimal_editable TO codeyard_writer;
GRANT UPDATE (amount, required_amount) ON OBJECT::fixture.decimal_editable TO codeyard_writer;
GRANT SELECT ON OBJECT::fixture.decimal_editable TO codeyard_reader;
CREATE TABLE fixture.desktop_decimal_editable(
    id int PRIMARY KEY, amount decimal(38,8) NULL, required_amount numeric(9,2) NOT NULL, rv rowversion NOT NULL
);
INSERT fixture.desktop_decimal_editable(id,amount,required_amount)
VALUES (1,{DECIMAL_EDIT_INITIAL},10.00),(2,20.00000000,20.00);
GRANT SELECT ON OBJECT::fixture.desktop_decimal_editable TO codeyard_writer;
GRANT UPDATE (amount, required_amount) ON OBJECT::fixture.desktop_decimal_editable TO codeyard_writer;
GRANT SELECT ON OBJECT::fixture.desktop_decimal_editable TO codeyard_reader;
CREATE TABLE fixture.edit_triggered(id int PRIMARY KEY, rv rowversion NOT NULL, quantity int NOT NULL);
INSERT fixture.edit_triggered (id,quantity) VALUES (1,70);
GRANT SELECT ON OBJECT::fixture.edit_triggered TO codeyard_writer;
GRANT UPDATE (quantity) ON OBJECT::fixture.edit_triggered TO codeyard_writer;
GRANT SELECT ON OBJECT::fixture.edit_triggered TO codeyard_reader;
GO
CREATE TRIGGER fixture.fixture_blocked_edit ON fixture.edit_triggered AFTER UPDATE AS
BEGIN
    SET NOCOUNT ON;
END;
GO
""", "sa", admin_password)
    for table in ("batch_editable", "desktop_batch_editable"):
        extras = BATCH_EDIT_EXTRAS if table == "batch_editable" else ()
        extra_defs = "".join(f", {column} int NOT NULL" for column in extras)
        extra_columns = "".join(f",{column}" for column in extras)
        first_extras = "".join(f",{value}" for value in range(101, 101 + len(extras)))
        second_extras = "".join(f",{value}" for value in range(201, 201 + len(extras)))
        execute(f"""
CREATE TABLE fixture.{table}(
    id int PRIMARY KEY, quantity int NOT NULL, caption nvarchar(12) COLLATE Latin1_General_100_CI_AS_SC NULL,
    amount decimal(38,8) NULL, protected_quantity int NOT NULL, rv rowversion NOT NULL{extra_defs}
);
INSERT fixture.{table}(id,quantity,caption,amount,protected_quantity{extra_columns})
VALUES (1,10,N'{TEXT_EDIT_INITIAL}',{DECIMAL_EDIT_INITIAL},99{first_extras}),
       (2,20,N'untouched',20.00000000,100{second_extras});
GRANT SELECT ON OBJECT::fixture.{table} TO codeyard_writer;
GRANT UPDATE (quantity,caption,amount{extra_columns}) ON OBJECT::fixture.{table} TO codeyard_writer;
GRANT SELECT ON OBJECT::fixture.{table} TO codeyard_reader;
GO
""", "sa", admin_password, database="codeyard_fixture")


def encode_request(payload, raw_parameters=None):
    document = json.dumps(payload)
    if raw_parameters is not None:
        # Deliberately construct a duplicate member an ordinary dict cannot express.
        assert "parameters" not in payload
        document = document[:-1] + ',"parameters":' + raw_parameters + "}"
    return document.encode()


def reader_source(port, folder, password):
    return {
        "engine": "sqlserver", "host": "127.0.0.1", "port": port, "database": "codeyard_fixture",
        "user": "codeyard_reader", "password": password, "read_only": True,
        "ca_certificate_pem": (folder / "ca.pem").read_text(encoding="ascii"),
    }


def companion_request(driver, source, operation, *, expected=True, raw_parameters=None, **fields):
    payload = {"operation": operation, "source": source, **fields}
    proc = subprocess.run([driver, f"--native-protocol={PROTOCOL}", operation],
                          input=encode_request(payload, raw_parameters), capture_output=True, timeout=20)
    require(proc.stdout.startswith(BANNER), f"{operation}: missing native protocol preamble")
    require(source["password"].encode() not in proc.stdout + proc.stderr, f"{operation}: credential exposed in response")
    conclusive = json.loads(proc.stdout[len(BANNER):]) if proc.stdout[len(BANNER):].strip() else {}
    rejected = proc.returncode != 0 or conclusive.get("native_read_issue") or conclusive.get("error")
    require(not rejected if expected else rejected, f"{operation}: {'request failed' if expected else 'expected rejection'}")
    return conclusive


def require_estimated_plan(reply, description):
    columns = ["Node", "Parent", "Physical operator", "Logical operator", "Estimated rows", "Estimated subtree cost"]
    require(reply.keys() == {"grid"} and isinstance(reply["grid"], dict), f"{description}: expected only a plan grid")
    grid = reply["grid"]
    rows = grid.get("rows")
    require(grid.keys() == {"columns", "rows", "more_rows", "hidden_columns"} and grid["columns"] == columns
            and isinstance(rows, list) and 1 <= len(rows) <= 200
            and grid["more_rows"] is False and grid["hidden_columns"] == 0,
            f"{description}: unexpected estimated-plan grid shape")
    parents = {}
    for row in rows:
        require(isinstance(row, list) and len(row) == len(columns) and all(
            isinstance(cell, dict) and cell.keys() == {"kind", "text"} and isinstance(cell["text"], str) for cell in row
        ), f"{description}: malformed plan cell")
        node, parent, physical, logical, estimated_rows, cost = row
        require(all(cell["kind"] == "text" for cell in (node, physical, logical, estimated_rows, cost))
                and re.fullmatch(r"0|[1-9][0-9]{0,9}", node["text"])
                and node["text"] not in parents
                and all(re.fullmatch(r"[A-Za-z][A-Za-z0-9 ()/-]{0,79}", cell["text"]) for cell in (physical, logical))
                and all(re.fullmatch(r"[0-9]+(?:\.[0-9]+)?(?:[Ee][+-]?[0-9]+)?", cell["text"])
                        for cell in (estimated_rows, cost)),
                f"{description}: invalid node, operator or estimate")
        if parent == {"kind": "null", "text": ""}:
            parents[node["text"]] = None
        else:
            require(parent["kind"] == "text" and parent["text"] in parents,
                    f"{description}: parent node must precede its child")
            parents[node["text"]] = parent["text"]
    require(sum(parent is None for parent in parents.values()) == 1, f"{description}: expected one plan root")


def verify_estimated_plans(driver, source, execute, admin_password):
    statement = "SELECT label FROM fixture.predicates WHERE id = 2;"
    query = companion_request(driver, source, "query", sql=statement)
    require(query.get("grid", {}).get("rows") == [[{"kind": "text", "text": PREDICATE_TEXT}]],
            "SQL Server plan fixture reader could not perform the ordinary SELECT")
    denied = companion_request(driver, source, "explain", expected=False, sql=statement)
    require(denied == {"native_read_issue": {"code": "permission_denied"}},
            "SQL Server estimated plan must require database SHOWPLAN permission")
    execute("GRANT SHOWPLAN TO codeyard_reader;\nGO\n", "sa", admin_password, database="codeyard_fixture")
    plain = companion_request(driver, source, "explain", sql=statement)
    require_estimated_plan(plain, "SQL Server literal SELECT")
    require(PREDICATE_TEXT not in json.dumps(plain, ensure_ascii=False),
            "SQL Server estimated plan exposed the underlying result row")

    bound = "SELECT label FROM fixture.predicates WHERE id BETWEEN {{lower}} AND {{upper}} AND id >= {{lower}};"
    discovery = companion_request(driver, source, "explain", sql=bound)
    require(discovery == {"required_parameters": ["lower", "upper"]},
            "SQL Server estimated plan lost first-use ordering for repeated bindings")
    parameters = {"lower": {"kind": "integer", "text": "1"}, "upper": {"kind": "integer", "text": "2"}}
    require_estimated_plan(companion_request(driver, source, "explain", sql=bound, parameters=parameters),
                           "SQL Server bound SELECT")
    malformed = [
        ("UPDATE fixture.predicates SET label = N'invalid' WHERE id = 2;", {}),
        (statement + " SELECT id FROM fixture.predicates;", {}),
        ("SELECT id FROM fixture.public_events;", {}),
        ("SELECT private_note FROM fixture.column_scope;", {}),
        (bound, {"parameters": {"lower": parameters["lower"]}}),
    ]
    for sql, arguments in malformed:
        refused = companion_request(driver, source, "explain", expected=False, sql=sql, **arguments)
        require(refused == {"native_read_issue": {"code": "syntax_error"}},
                "SQL Server estimated plan accepted an invalid SELECT or binding")
    require(companion_request(driver, source, "query", sql=statement).get("grid") == query["grid"],
            "SQL Server estimated plan changed the ordinary read result")


def verify_blocked_work_cancellation(driver, source, execute, start_holder, admin_password):
    def observe(statement):
        return execute(statement + "\nGO\n", "sa", admin_password, timeout=4, database="codeyard_fixture").strip()

    def await_session(statement, process, message):
        deadline = time.monotonic() + 7
        while time.monotonic() < deadline:
            require(process.poll() is None, message)
            candidate = observe(statement)
            if candidate:
                require(re.fullmatch(rb"[1-9][0-9]{0,4}", candidate) is not None, message)
                return int(candidate)
            time.sleep(0.1)
        raise RuntimeError(message)

    def stop(process):
        if process.poll() is None:
            process.kill()
        process.wait(timeout=5)

    def cancel_blocked(operation, route, fields, blocker):
        child = subprocess.Popen([driver, f"--native-protocol={PROTOCOL}", operation],
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            banner = bytearray()
            deadline = time.monotonic() + 5
            while len(banner) < len(BANNER):
                ready, _, _ = select.select([child.stdout], [], [], max(0, deadline - time.monotonic()))
                require(ready, f"{route}: native preamble timed out")
                chunk = os.read(child.stdout.fileno(), len(BANNER) - len(banner))
                require(chunk, f"{route}: native preamble ended early")
                banner.extend(chunk)
            require(banner == BANNER, f"{route}: wrong native preamble")
            child.stdin.write(encode_request({"operation": operation, "source": source, **fields}))
            child.stdin.close()
            child.stdin = None

            # go-mssqldb sends bound arguments as an sp_executesql RPC. SQL Server can
            # expose the generated statement directly or inside the RPC input text.
            # Match the statement shape in either representation, never the bound value.
            bound_predicate = ("AND CHARINDEX(N' WHERE [cy_src].[id] = @term0',observed.statement_text)>0"
                               if "parameters" in fields else "")
            waiter = await_session(f"""
SELECT r.session_id
FROM sys.dm_exec_requests AS r
JOIN sys.dm_exec_sessions AS s ON s.session_id=r.session_id
OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) AS query_text
OUTER APPLY sys.dm_exec_input_buffer(r.session_id,r.request_id) AS input_text
WHERE r.blocking_session_id={blocker} AND r.database_id=DB_ID()
  AND LEFT(r.wait_type,6)=N'LCK_M_' AND s.original_login_name=N'codeyard_reader'
  AND s.program_name=N'Codeyard Database Manager'
  AND EXISTS (
      SELECT 1 FROM (VALUES (query_text.[text]), (input_text.event_info)) AS observed(statement_text)
      WHERE CHARINDEX(N'FROM [fixture].[cancel_read] AS [cy_src]',observed.statement_text)>0
        {bound_predicate}
  );
""", child, f"{route}: SQL Server did not observe the companion waiting on the fixture lock")
            encryption = observe(f"""
SELECT c.encrypt_option
FROM sys.dm_exec_requests AS r
JOIN sys.dm_exec_connections AS c ON c.connection_id=r.connection_id
WHERE r.session_id={waiter} AND r.blocking_session_id={blocker} AND r.database_id=DB_ID();
""")
            require(encryption == b"TRUE", f"{route}: SQL Server did not confirm encryption on the blocked connection")
            child.terminate()
            reply, stderr = child.communicate(timeout=5)
            require(not stderr, f"{route}: cancellation emitted unexpected diagnostics")
            if operation == "query":
                require(child.returncode == 0 and reply == b'{"native_read_issue":{"code":"cancelled"}}\n',
                        f"{route}: missing exact native cancellation receipt")
            else:
                _, rows = unpack_export(BANNER + reply)
                require(child.returncode == 1 and rows is None,
                        f"{route}: canceled export must exit unsuccessfully without a success footer")

            # Keep the lock held while independently checking the canceled request disappeared on the server.
            deadline = time.monotonic() + 4
            # SQL Server reuses the lowest free session id, so the observing connection can inherit the waiter's id once the
            # waiter is gone and would then see its own request.
            while observe(f"SELECT session_id FROM sys.dm_exec_requests WHERE session_id={waiter} AND session_id<>@@SPID;"):
                require(time.monotonic() < deadline, f"{route}: blocked request remained active after cancellation")
                time.sleep(0.1)
            require(observe(holder_sql) == str(blocker).encode("ascii"),
                    f"{route}: fixture released its lock before cancellation could be verified")
        finally:
            stop(child)

    observe("""
CREATE TABLE fixture.cancel_read(id int PRIMARY KEY, qty int NOT NULL);
INSERT INTO fixture.cancel_read VALUES (1, 7), (2, 23);
UPDATE STATISTICS fixture.cancel_read WITH FULLSCAN;
GRANT SELECT ON OBJECT::fixture.cancel_read TO codeyard_reader;
""")
    require(observe("SELECT CAST(is_read_committed_snapshot_on AS int) FROM sys.databases WHERE database_id=DB_ID();")
            == b"0", "Cancellation fixture needs locking read-committed isolation")

    # An independent admin session identifies the exact holder by nonce and verifies its granted table lock.
    nonce = secrets.token_hex(16)
    holder_sql = f"""
SELECT DISTINCT s.session_id
FROM sys.dm_exec_sessions AS s
JOIN sys.dm_tran_locks AS l ON l.request_session_id=s.session_id
WHERE SUBSTRING(s.context_info,1,16)=0x{nonce} AND l.resource_database_id=DB_ID()
  AND l.resource_type=N'OBJECT' AND l.resource_associated_entity_id=OBJECT_ID(N'fixture.cancel_read',N'U')
  AND l.request_mode=N'X' AND l.request_status=N'GRANT';
"""
    selections = {
        "table": {"object": {"schema": "fixture", "name": "cancel_read", "kind": "table"}},
        "query": {
            "sql": "SELECT id, qty FROM fixture.cancel_read WHERE id = {{fixture_id}};",
            "parameters": {"fixture_id": {"kind": "integer", "text": "2"}},
        },
    }
    holder = start_holder()
    try:
        holder.stdin.write(f"""
SET NOCOUNT ON;
SET CONTEXT_INFO 0x{nonce};
BEGIN TRANSACTION;
UPDATE fixture.cancel_read WITH (TABLOCKX) SET qty=99 WHERE id=1;
GO
""".encode("ascii"))
        holder.stdin.flush()
        blocker = await_session(holder_sql, holder, "SQL Server cancellation fixture did not hold its table lock")

        cancel_blocked("query", "SQL Server read", selections["query"], blocker)
        plan = companion_request(driver, source, "explain", **selections["query"])
        require_estimated_plan(plan, "SQL Server bound SELECT during a verified data lock")
        require(observe(holder_sql) == str(blocker).encode("ascii"),
                "SQL Server estimated plan completed after the fixture released its lock")
        for selection, fields in selections.items():
            for format_name in ("csv", "jsonl"):
                cancel_blocked(f"native-export-{format_name}", f"SQL Server {selection} {format_name} export",
                               fields, blocker)
        holder.stdin.write(b"ROLLBACK TRANSACTION;\nGO\n")
        holder.stdin.close()
        require(holder.wait(timeout=5) == 0, "SQL Server cancellation fixture transaction did not roll back")
    finally:
        stop(holder)

    require(observe("SELECT CONCAT(id,N'|',qty) FROM fixture.cancel_read ORDER BY id;").splitlines() == [b"1|7", b"2|23"],
            "SQL Server cancellation fixture did not preserve committed data")
    result = companion_request(driver, source, "query", **selections["query"])
    grid = result.get("grid") or {}
    require(grid.get("columns") == ["id", "qty"] and grid.get("rows") == [
        [{"kind": "text", "text": "2"}, {"kind": "text", "text": "23"}],
    ], "A fresh SQL Server query did not read the original committed row after cancellation")
    for selection, fields in selections.items():
        expected = [(1, 7), (2, 23)] if selection == "table" else [(2, 23)]
        raw, count = companion_export(driver, source, "csv", **fields)
        require(count == len(expected) and list(csv.reader(io.StringIO(raw.decode("utf-8"), newline=""))) ==
                [["id", "qty"], *[[str(key), str(qty)] for key, qty in expected]],
                "A fresh SQL Server CSV export changed the original committed results after cancellation")
        raw, count = companion_export(driver, source, "jsonl", **fields)
        rows = [json.loads(line) for line in raw.splitlines()]
        require(count == len(expected) and rows == [{"id": key, "qty": qty} for key, qty in expected]
                and all(type(value) is int for row in rows for value in row.values()),
                "A fresh SQL Server JSON Lines export changed the original typed results after cancellation")


def verify(driver, port, folder, password, *, edit_fixture=None):
    source = reader_source(port, folder, password)

    def request(operation, *, endpoint=None, expected=True, raw_parameters=None, **fields):
        return companion_request(driver, source if endpoint is None else endpoint, operation,
                                 expected=expected, raw_parameters=raw_parameters, **fields)

    require(request("verify-profile").get("profile_verified") is True, "SQL Server profile was not verified")
    diagnostics = request("connection-diagnostics").get("grid", {})
    checks = {label["text"]: result["text"] for label, result in diagnostics.get("rows", [])}
    require(checks.get("Engine") == "SQL Server" and checks.get("Transport") == "TLS (verified)"
            and checks.get("TLS version") == "TLS 1.2" and checks.get("Read-only transaction") == "Not available"
            and checks.get("Database") == "codeyard_fixture", "SQL Server diagnostics did not prove the expected connection")
    for override, code in (
        ({"password": "deliberately-wrong!"}, "authentication_failed"),
        ({"host": "localhost"}, "tls_failed"),
        ({"ca_certificate_pem": (folder / "other-ca.pem").read_text(encoding="ascii")}, "tls_failed"),
        ({"local_plaintext": True}, None),
        ({"read_only": False}, None),
    ):
        result = request("verify-profile", endpoint={**source, **override}, expected=False)
        if code is not None:
            require(result.get("native_read_issue", {}).get("code") == code, f"Expected SQL Server {code}")
    require(request("verify-profile").get("profile_verified") is True, "Valid TLS stopped working after rejected attempts")
    require("fixture" in request("native-schema-names").get("schema_names", []), "Fixture schema is missing")
    objects = request("objects").get("objects", [])
    relation = {"schema": "fixture", "name": "events", "kind": "table"}
    require(relation in objects and all(item.get("name") != "ungranted" for item in objects), "Incorrect SQL Server table visibility")
    verify_relationships(request, objects)
    catalog = request("sql-catalog").get("sql_catalog", {})
    suggestions = {(table["schema"], table["name"]): table["columns"] for table in catalog.get("tables", [])}
    require(suggestions.get(("fixture", "events")) == ["id", "label", "score"]
            and suggestions.get(("fixture", "long_keys")) == ["external_id", "ordinal"]
            and suggestions.get(("fixture", "column_scope")) == ["id", "public_note"]
            and ("fixture", "public_events") not in suggestions,
            "SQL Server completion included a nonqueryable object or omitted readable base columns")
    metadata = {"schema": "fixture", "name": "metadata", "kind": "table"}
    structure = request("relation-structure", object=metadata).get("structure", {})
    require(structure.get("relation") == metadata, "SQL Server structure identifies a different table")
    columns_by_name = {column["name"]: column for column in structure.get("columns", [])}
    require(list(columns_by_name) == ["id", "parent_id", "code", "quantity", "doubled"],
            "Incorrect SQL Server column inventory")
    require(columns_by_name["id"]["data_type"] == "int" and columns_by_name["id"]["identity"] is True
            and columns_by_name["id"]["primary_key"] == 1 and columns_by_name["parent_id"]["nullable"] is True,
            "Incorrect SQL Server identity, nullability or primary key order")
    require(columns_by_name["quantity"]["data_type"] == "decimal(18,4)" and columns_by_name["code"]["data_type"] == "nvarchar(16)"
            and "new" in columns_by_name["code"].get("default", {}).get("text", "")
            and columns_by_name["doubled"]["generated"] is True and "quantity" in columns_by_name["doubled"].get("default", {}).get("text", ""),
            "Incorrect SQL Server type modifiers, defaults or computed expressions")
    require(any(part.get("name") == "IX_metadata_code" and part.get("position") == 1
                and "code" in part.get("key_part", {}).get("text", "") for part in structure.get("indexes", [])),
            "SQL Server index metadata is missing")
    require(any(constraint.get("name") == "FK_metadata_parent"
                and "parents" in constraint.get("definition", {}).get("text", "") for constraint in structure.get("constraints", [])),
            "SQL Server foreign key metadata is missing")
    view = {"schema": "fixture", "name": "metadata_codes", "kind": "view"}
    view_structure = request("relation-structure", object=view).get("structure", {})
    require(view_structure.get("relation") == view
            and [column.get("name") for column in view_structure.get("columns", [])] == ["id", "code"]
            and "SELECT id, code FROM fixture.metadata" in view_structure.get("definition", {}).get("text", ""),
            "SQL Server view metadata is missing")
    limited_table = {"schema": "fixture", "name": "column_scope", "kind": "table"}
    limited = request("relation-structure", object=limited_table).get("structure", {})
    limited_columns = {column["name"]: column for column in limited.get("columns", [])}
    require(list(limited_columns) == ["id", "public_note", "visible_calc"]
            and limited_columns["visible_calc"].get("generated") is True and "default" not in limited_columns["visible_calc"]
            and limited.get("columns_truncated") is True and limited.get("indexes_truncated") is True
            and not limited.get("indexes"), "SQL Server exposed metadata outside the visible column scope")
    limited_view = request("relation-structure", object={**view, "name": "public_events"}).get("structure", {})
    require([column.get("name") for column in limited_view.get("columns", [])] == ["id", "label"]
            and not limited_view.get("definition"), "SQL Server exposed a view definition without permission")
    for name, columns, hidden_constraints in (
        ("compare_source", [("id", "int", False), ("amount", "int", False), ("old_value", "nvarchar(32)", True)], False),
        ("compare_target", [("id", "int", False), ("amount", "bigint", True), ("new_value", "nvarchar(32)", True)], True),
    ):
        compared = request("relation-structure", object={"schema": "fixture", "name": name, "kind": "table"}).get("structure", {})
        require([(column.get("name"), column.get("data_type"), column.get("nullable")) for column in compared.get("columns", [])] == columns
                and compared.get("columns_truncated") is False and compared.get("constraints_truncated") is hidden_constraints
                and compared.get("constraints") == [],
                "SQL Server column-comparison fixture did not provide complete columns independently of hidden constraints")
    request("relation-structure", object={**metadata, "schema": "dbo", "name": "ungranted"}, expected=False)
    columns = ["id", "label", "score"]
    for page, first, count, more in ((0, "1", 50, True), (1, "51", 11, False)):
        preview = request("open-object", object=relation,
                          browse={"page": page, "sorts": [{"column": "id", "descending": False}]}).get("grid", {})
        rows = preview.get("rows", [])
        require(preview.get("columns") == columns and preview.get("more_rows") is more
                and len(rows) == count and rows[0][0].get("text") == first, "Incorrect SQL Server preview page")
        if page == 0:
            require(rows[0][1].get("text") == "çağrı", "SQL Server Unicode preview value did not round-trip")
    request("open-object", object={**relation, "schema": "dbo", "name": "ungranted"}, expected=False)
    for page, expected_values in ((0, range(1, 51)), (1, range(51, 62))):
        long_keys = request("open-object", object={**relation, "name": "long_keys"}, browse={"page": page}).get("grid", {})
        require(long_keys.get("columns") == ["external_id", "ordinal"] and long_keys.get("more_rows") is (page == 0)
                and [int(cells[1]["text"]) for cells in long_keys.get("rows", [])] == list(expected_values),
                "SQL Server page sorted by the truncated representation of a long primary key")
    quoted = {"schema": "odd.schema", "name": "literal]table", "kind": "table"}
    filtered = request("open-object", object=quoted,
                       browse={"filters": [{"column": "note", "value": "%_"}]}).get("grid", {})
    require(filtered.get("columns") == ["row]id", "note"] and len(filtered.get("rows", [])) == 1
            and filtered["rows"][0][1].get("text") == "100%_ok", "SQL Server identifiers or literal filters did not round-trip")
    selected = request("query", sql="SELECT e.[id], e.[label] FROM [fixture].[events] AS e WHERE e.[id] = 1;").get("grid", {})
    require(selected.get("columns") == ["id", "label"] and [[cell["text"] for cell in row] for row in selected.get("rows", [])] == [["1", "çağrı"]],
            "SQL Server SELECT did not return the exact projection and bound row")
    ordered = request("query", sql="SELECT [e]].x].id FROM fixture.events AS [e]].x] WHERE [e]].x].label = N'event' ORDER BY [e]].x].id DESC").get("grid", {})
    require(ordered.get("rows", [])[0][0].get("text") == "61" and len(ordered["rows"]) == 60,
            "SQL Server SELECT did not filter and order the typed rows")
    bounded = request("query", sql="SELECT id FROM fixture.many ORDER BY id").get("grid", {})
    require(len(bounded.get("rows", [])) == 200 and bounded.get("more_rows") is True,
            "SQL Server SELECT exceeded its result limit")
    for statement in ("SELECT id INTO fixture.not_allowed FROM fixture.events", "SELECT id FROM fixture.events; DELETE FROM fixture.events",
                      "DELETE FROM fixture.events", "SELECT id FROM fixture.metadata_codes", "SELECT * FROM dbo.ungranted",
                      "SELECT other.id FROM fixture.events AS e", "SELECT e.id FROM fixture.events AS e ORDER BY other.id"):
        result = request("query", sql=statement, expected=False)
        require(result.get("native_read_issue", {}).get("code") == "syntax_error", "SQL Server SELECT scope was not enforced")

    select_checks = verify_exports(driver, source, request)
    trigger_drift_refused = False
    if edit_fixture is not None:
        trigger_drift_refused = verify_row_edits(driver, source, folder, *edit_fixture)
    return select_checks, trigger_drift_refused


def verify_relationships(request, objects):
    focal = {"schema": "fixture", "name": "er_focal", "kind": "table"}
    partial = {"schema": "er.links", "name": "partial_parent", "kind": "table"}
    require(focal in objects and partial in objects,
            "SQL Server relationship fixture did not expose its focal and column-scoped tables in the catalog")
    snapshot = request("object-relationships", object=focal).get("snapshot", {})
    require(snapshot.get("engine") == "sqlserver" and snapshot.get("relationships_limited") is True,
            "The least-privilege SQL Server relationship receipt did not report incomplete visibility")
    tables = snapshot.get("tables", [])
    index = {(entry["object"]["schema"], entry["object"]["name"]): entry for entry in tables}
    require(len(tables) == 3 and set(index) == {("fixture", "er_focal"), ("er.links", "parent]table"), ("er.links", "child_table")}
            and all(entry["object"]["kind"] == "table" and entry["columns"] == [] and entry["facets"] == {} for entry in tables),
            "SQL Server returned an unrelated or inaccessible relationship peer, or omitted a visible peer")

    def key(name, target_schema, target_name, pairs, update="NO ACTION", delete="NO ACTION"):
        return {"name": name, "target_schema": target_schema, "target_name": target_name,
                "columns": [{"from": source, "to": target} for source, target in pairs],
                "on_update": update, "on_delete": delete, "match": "NONE"}

    keys = index[("fixture", "er_focal")]["foreign_keys"]
    outgoing = {entry["name"]: entry for entry in keys}
    require(len(keys) == 2 and outgoing == {
        "fk_er_focal_parent": key("fk_er_focal_parent", "er.links", "parent]table", [("parent_tenant", "tenant_id"), ("parent_id", "id")], update="CASCADE"),
        "fk_er_focal_self": key("fk_er_focal_self", "fixture", "er_focal", [("previous_tenant", "tenant_id"), ("previous_id", "id")]),
    }, "SQL Server outbound and self foreign keys changed exact direction, actions or catalog pair order")
    require(index[("er.links", "parent]table")]["foreign_keys"] == []
            and index[("er.links", "child_table")]["foreign_keys"] == [
                key("fk_er_child_focal", "fixture", "er_focal", [("focal_tenant", "tenant_id"), ("focal_id", "id")], delete="CASCADE"),
            ], "SQL Server inbound foreign-key mapping changed or overran its focal scope")
    encoded = json.dumps(snapshot)
    require(all(name not in encoded for name in ("private_parent", "private_child", "partial_parent", "fk_er_focal_private", "fk_er_focal_partial")),
            "SQL Server relationship response exposed inaccessible metadata")
    hidden = {"schema": "er.links", "name": "private_parent", "kind": "table"}
    require("snapshot" not in request("object-relationships", object=hidden, expected=False),
            "SQL Server returned relationship metadata for an inaccessible focal table")


def unpack_export(output):
    require(output.startswith(BANNER), "SQL Server export is missing its native protocol preamble")
    stream = output[len(BANNER):]
    if not stream:
        return b"", None
    require(stream.startswith(EXPORT_MAGIC), "SQL Server export is missing its stream signature")
    offset = len(EXPORT_MAGIC)
    chunks = []
    while offset < len(stream):
        require(offset + 4 <= len(stream), "SQL Server export emitted a partial frame length")
        size = int.from_bytes(stream[offset:offset + 4], "big")
        offset += 4
        if size == 0:
            require(len(stream) == offset + 4, "SQL Server export emitted a malformed terminal frame")
            return b"".join(chunks), int.from_bytes(stream[offset:], "big")
        require(size <= 64 * 1024 and offset + size <= len(stream), "SQL Server export emitted an invalid payload frame")
        chunks.append(stream[offset:offset + size])
        offset += size
    return b"".join(chunks), None


def companion_export(driver, source, format_name, *, expected=True, raw_parameters=None, no_frames=False, **fields):
    operation = f"native-export-{format_name}"
    payload = {"operation": operation, "source": source, **fields}
    proc = subprocess.run([driver, f"--native-protocol={PROTOCOL}", operation],
                          input=encode_request(payload, raw_parameters), capture_output=True, timeout=20)
    require(source["password"].encode() not in proc.stdout + proc.stderr,
            "SQL Server export exposed a fixture credential")
    output, rows = unpack_export(proc.stdout)
    if expected:
        require(proc.returncode == 0 and rows is not None, "SQL Server export did not finish successfully")
    else:
        require(proc.returncode != 0 and rows is None, "Rejected SQL Server export emitted a success footer")
    if no_frames:
        require(proc.stdout == BANNER, "Rejected SQL Server routing or bindings must not open an export stream")
    return output, rows


def verify_exports(driver, source, request):
    def export(format_name, **fields):
        return companion_export(driver, source, format_name, **fields)

    fields = ["id", "body", "payload", "exact_value", "wide_id", "note", "flag"]
    relation = {"schema": "fixture", "name": "exports", "kind": "table"}
    preview = request("query", sql=f"SELECT {', '.join(fields)} FROM fixture.exports WHERE id=1").get("grid", {})
    rows = preview.get("rows", [])
    first = rows[0] if rows else []
    require(len(first) == len(fields) and first[1].get("kind") == "truncated" and first[1].get("text") != EXPORT_TEXT
            and first[2].get("kind") == "blob" and first[2].get("text", "").endswith("…"),
            "SQL Server fixture did not exercise separate clipped preview and full export values")
    sources = [
        {"object": relation, "browse": {"sorts": [{"column": "id", "descending": True}]}},
        {"sql": "SELECT e.* FROM fixture.exports AS e ORDER BY e.id DESC"},
    ]
    expected_csv = [
        fields,
        ["2", "'=1+2", r"\N", "-0.010000", "-9223372036854775808", r"\E", "false"],
        ["1", EXPORT_TEXT, r"\B" + EXPORT_BINARY.hex(), EXPORT_DECIMAL, str(EXPORT_BIGINT), r"\N", "true"],
    ]
    expected_json = [
        dict(zip(fields, [2, "=1+2", None, Decimal("-0.010000"), -9223372036854775808, "", False])),
        dict(zip(fields, [1, EXPORT_TEXT, {"$binary": base64.b64encode(EXPORT_BINARY).decode("ascii")},
                          Decimal(EXPORT_DECIMAL), EXPORT_BIGINT, None, True])),
    ]
    for selection in sources:
        raw, count = export("csv", **selection)
        require(count == 2 and list(csv.reader(io.StringIO(raw.decode("utf-8"), newline=""))) == expected_csv,
                "SQL Server CSV did not preserve the full typed fixture including binary and spreadsheet cells")
        raw, count = export("jsonl", **selection)
        rows = [json.loads(line, parse_float=Decimal) for line in raw.splitlines()]
        require(count == 2 and rows == expected_json and all(type(row["flag"]) is bool for row in rows)
                and all(type(row["id"]) is int and type(row["wide_id"]) is int and type(row["exact_value"]) is Decimal for row in rows),
                "SQL Server JSON Lines changed a full text, binary, decimal, integer, boolean or NULL value")

    filtered, count = export("jsonl", object=relation, browse={"filters": [{"column": "body", "value": "complete tail"}]})
    require(count == 1 and json.loads(filtered, parse_float=Decimal) == expected_json[1],
            "SQL Server relation export did not apply its browse filter to the full value")
    all_rows, count = export("jsonl", sql="SELECT id FROM fixture.many ORDER BY id")
    require(count == 205 and [json.loads(row) for row in all_rows.splitlines()] == [{"id": n} for n in range(1, 206)],
            "SQL Server export stopped at the preview row cap or changed row order")
    oversized_preview = request("query", sql="SELECT body FROM fixture.export_oversize").get("grid", {}).get("rows", [])
    require(len(oversized_preview) == 1 and len(oversized_preview[0]) == 1
            and oversized_preview[0][0].get("kind") == "truncated",
            "SQL Server oversized test cell was not accessible through the bounded preview")
    export("jsonl", expected=False, object={**relation, "name": "export_oversize"})
    export("csv", expected=False, sql="SELECT body FROM fixture.export_oversize")
    export("jsonl", expected=False, sql="SELECT id FROM fixture.exports; DELETE FROM fixture.exports")
    export("csv", expected=False, object={"schema": "dbo", "name": "ungranted", "kind": "table"})
    verify_comparison_predicates(request, export)
    range_checks = verify_between_predicates(request, export)
    verify_like_predicates(request, export)
    verify_top(request, export)
    pagination_checks = verify_offset_fetch(request, export)
    verify_parameters(request, export)
    verify_temporal_predicates(request, export)
    verify_guid_predicates(request, export)
    verify_decimal_predicates(request, export)
    verify_membership_predicates(request, export)
    verify_count_aggregates(request, export)
    verify_grouped_count_aggregates(request, export)
    verify_distinct_count_aggregates(request, export)
    return {
        "range_predicate_cases": range_checks,
        "offset_fetch_cases": pagination_checks,
    }


def verify_select_id_rows(request, export, sql, arguments, ids, description):
    verify_select_rows(request, export, sql, arguments, ["id"], [(key,) for key in ids], description)


def verify_select_rows(request, export, sql, arguments, columns, rows, description):
    grid = request("query", sql=sql, **arguments).get("grid", {})
    require(grid.get("columns") == columns and grid.get("rows") == [
        [{"kind": "null", "text": ""} if value is None else {"kind": "text", "text": str(value)}
         for value in row] for row in rows[:200]
    ] and grid.get("more_rows") is (len(rows) > 200) and grid.get("hidden_columns") == 0,
            f"{description} preview selected unexpected rows")
    raw, count = export("csv", sql=sql, **arguments)
    require(count == len(rows) and list(csv.reader(io.StringIO(raw.decode("utf-8"), newline="")))
            == [columns, *[[r"\N" if value is None else str(value) for value in row] for row in rows]],
            f"{description} CSV disagrees with preview")
    raw, count = export("jsonl", sql=sql, **arguments)
    decoded = [json.loads(line) for line in raw.splitlines()]
    require(count == len(rows) and decoded == [dict(zip(columns, row)) for row in rows]
            and all(type(record[column]) is type(value) for record, row in zip(decoded, rows)
                    for column, value in zip(columns, row)),
            f"{description} JSON Lines disagrees with preview")


def verify_guid_predicates(request, export):
    select = "SELECT id FROM fixture.guid_predicates WHERE "
    bound = select + "item_guid IN ({{first}}, {{second}})"
    order = " ORDER BY id"

    def binding(**values):
        return {"parameters": {name: {"kind": "null"} if value is None else {"kind": "text", "text": value}
                               for name, value in values.items()}}

    require(request("query", sql=bound + order) == {"required_parameters": ["first", "second"]},
            "SQL Server GUID membership changed parameter discovery order")
    for sql, arguments, ids in (
        (select + f"item_guid = N'{GUID_FIRST.lower()}'", {}, [1]),
        (select + "item_guid <> {{value}}", binding(value=GUID_FIRST), [2]),
        (bound, binding(first=GUID_SECOND.lower(), second=GUID_FIRST), [1, 2]),
        (select + "item_guid NOT IN ({{value}})", binding(value=GUID_SECOND), [1]),
        (select + "item_guid NOT IN ({{value}}, NULL)", binding(value=GUID_SECOND), []),
        (select + "item_guid IN ({{value}}, {{missing}})", binding(value=GUID_SECOND, missing=None), [2]),
        (select + "item_guid IS NULL", {}, [3]),
    ):
        verify_select_id_rows(request, export, sql + order, arguments, ids, "SQL Server GUID predicate")

    scalar = select + "item_guid = {{value}}"
    for sql, arguments in (
        (select + f"item_guid = '{GUID_FIRST}suffix'", {}),
        (scalar, binding(value=GUID_FIRST + " ")),
        (scalar, binding(value=GUID_FIRST.replace("-", ""))),
        (scalar, binding(value="{" + GUID_FIRST + "}")),
        (scalar, binding(value=GUID_FIRST[:-1] + "Z")),
        (scalar, {"parameters": {"value": {"kind": "integer", "text": "1"}}}),
    ):
        require(request("query", sql=sql, expected=False, **arguments) == {"native_read_issue": {"code": "syntax_error"}},
                "SQL Server accepted an invalid GUID operand")
        for format_name in ("csv", "jsonl"):
            export(format_name, expected=False, no_frames=True, sql=sql, **arguments)


def verify_decimal_predicates(request, export):
    select = "SELECT id FROM fixture.decimal_predicates WHERE "
    first, adjacent = DECIMAL_PREDICATE_FIRST, DECIMAL_PREDICATE_NEXT

    def binding(**values):
        return {"parameters": {
            name: ({"kind": "null"} if value is None else
                   {"kind": "integer" if isinstance(value, int) else "text", "text": str(value)})
            for name, value in values.items()
        }}

    bound_range = select + "exact_amount BETWEEN {{low}} AND {{high}} AND exact_amount >= {{low}}"
    require(request("query", sql=bound_range) == {"required_parameters": ["low", "high"]},
            "SQL Server did not discover repeated exact decimal parameters in first-use order")
    cases = [
        (select + f"exact_amount = {adjacent}", {}, [2], "bare equality at precision 38"),
        (select + f"exact_amount = '{first}'", {}, [1], "quoted equality at precision 38"),
        (select + "exact_amount <> {{value}}", binding(value=first), [2, 3, 4, 6], "bound inequality excludes NULL"),
        (select + f"exact_amount >= {first} AND " + "exact_amount < {{end}}", binding(end=adjacent), [1], "ordered adjacent decimals"),
        (select + "exact_amount IN ({{value}}, NULL, '2')", binding(value=adjacent), [2, 4], "mixed membership and scale padding"),
        (select + f"exact_amount NOT IN ('{first}', NULL)", {}, [], "NOT IN with NULL"),
        (bound_range, binding(high=adjacent, low=first), [1, 2], "bound inclusive range"),
        (select + f"exact_amount BETWEEN -{first} AND 0", {}, [3, 6], "negative bare range bound"),
        (select + "exact_amount NOT BETWEEN {{low}} AND " + f"'{first}'", binding(low=None), [2], "NOT BETWEEN with a NULL bound"),
        (select + "fixed_amount = '1.2'", {}, [1], "numeric pads a short scale exactly"),
        (select + "fixed_amount > 1.20 AND fixed_amount <= {{end}}", binding(end="1.21"), [2], "adjacent numeric hundredths"),
        (select + "exact_amount > {{zero}} AND exact_amount <= 2", binding(zero=0), [4], "ordered integer operands"),
        (select + "fixed_amount BETWEEN 0 AND {{end}}", binding(end=2), [1, 2, 4, 6], "integer range operands"),
    ]
    for sql, arguments, ids, description in cases:
        verify_select_id_rows(request, export, sql + " ORDER BY id;", arguments, ids, f"SQL Server decimal {description}")

    invalid = [
        (select + "fixed_amount = '1.200'", {}, "quoted extra scale even with a trailing zero"),
        (select + "fixed_amount >= 1.201", {}, "bare extra scale"),
        (select + "fixed_amount BETWEEN 0 AND {{end}}", binding(end="1.200"), "bound extra scale"),
        (select + f"exact_amount IN ('{first}0')", {}, "precision-38 value with extra scale"),
        (select + "fixed_amount = '10000000.00'", {}, "numeric integral overflow"),
        (select + "fixed_amount > {{value}}", binding(value=10000000), "integer binding overflows numeric"),
        (select + "exact_amount <= '1000000000000000000000000000000.00000001'", {}, "decimal integral overflow"),
        (select + "fixed_amount = 1.2e0", {}, "bare exponent"),
        (select + "fixed_amount = {{value}}", binding(value="1.2e0"), "bound exponent"),
        (select + "fixed_amount IN (1.20, '1,21')", {}, "malformed numeric list item"),
        (select + "fixed_amount >= {{value}}", {"parameters": {"value": {"kind": "real", "text": "1.2"}}}, "approximate binding"),
    ]
    for sql, arguments, description in invalid:
        require(request("query", sql=sql, expected=False, **arguments) == {"native_read_issue": {"code": "syntax_error"}},
                f"SQL Server decimal predicate accepted {description}")
        for format_name in ("csv", "jsonl"):
            export(format_name, expected=False, no_frames=True, sql=sql, **arguments)


def verify_temporal_predicates(request, export):
    select = "SELECT id FROM fixture.temporal_predicates"
    tick = "2024-02-29T12:34:56.1234567"
    next_tick = "2024-02-29T12:34:56.1234568"
    bound_range = select + " WHERE observed_at > {{lower}} AND observed_at <= {{upper}} ORDER BY id;"

    def binding(**values):
        return {"parameters": {name: {"kind": "text", "text": value} for name, value in values.items()}}

    require(request("query", sql=bound_range) == {"required_parameters": ["lower", "upper"]},
            "SQL Server temporal parameter discovery changed its first-use order")
    cases = [
        ("calendar_day = '2024-02-29'", {}, [2, 3]),
        ("calendar_day >= {{day}} AND calendar_day < '2024-03-01'", binding(day="2024-02-29"), [2, 3]),
        ("calendar_day <> '2024-02-29'", {}, [1, 4]),
        (f"observed_at = '{tick}'", {}, [2]),
        ("observed_at > {{lower}} AND observed_at <= {{upper}}", binding(lower=tick, upper=next_tick), [3]),
        ("observed_at != {{instant}}", binding(instant=tick), [1, 3, 4]),
        (f"observed_at >= '2024-02-29T12:34:56.1' AND observed_at < '{next_tick}'", {}, [2]),
        ("observed_at = '2024-03-01T00:00:00'", {}, [4]),
    ]
    # The projection isolates predicate precision from temporal result formatting.
    for index, (predicate, arguments, ids) in enumerate(cases, start=1):
        sql = f"{select} WHERE {predicate} ORDER BY id;"
        verify_select_id_rows(request, export, sql, arguments, ids, f"SQL Server temporal predicate {index}")

    invalid = [
        (f"{select} WHERE calendar_day = '2023-02-29';", {}),
        (f"{select} WHERE calendar_day = {{{{day}}}};", binding(day="02/29/2024")),
        (f"{select} WHERE calendar_day <= {{{{day}}}};", binding(day="2024-02-29T00:00:00")),
        (f"{select} WHERE observed_at = '2024-02-29T24:00:00';", {}),
        (f"{select} WHERE observed_at >= {{{{instant}}}};", binding(instant=tick + "9")),
        (f"{select} WHERE observed_at = {{{{instant}}}};", binding(instant=tick + "Z")),
        ("SELECT id FROM fixture.parameter_rows WHERE label >= {{day}};", binding(day="2024-02-29")),
    ]
    for index, (sql, arguments) in enumerate(invalid, start=1):
        reply = request("query", sql=sql, expected=False, **arguments)
        require(reply == {"native_read_issue": {"code": "syntax_error"}},
                f"SQL Server temporal rejection case {index} did not fail closed")
        for format_name in ("csv", "jsonl"):
            export(format_name, expected=False, no_frames=True, sql=sql, **arguments)


def verify_membership_predicates(request, export):
    select = "SELECT id FROM fixture.predicates WHERE "
    date_select = "SELECT id FROM fixture.temporal_predicates WHERE "
    grouped = ("amount IN ({{value}}, {{unknown}}, {{value}}, {{other}}) "
               "AND id >= {{minimum}} AND id <> {{other}}")
    quoted = "N'" + PREDICATE_TEXT.replace("'", "''") + "'"
    max_list = ", ".join(str(key) for key in range(1, 17))

    def binding(**values):
        return {"parameters": {
            name: ({"kind": "null"} if value is None else
                   {"kind": "integer" if isinstance(value, int) else "text", "text": str(value)})
            for name, value in values.items()
        }}

    require(request("query", sql=select + grouped) == {"required_parameters": ["value", "unknown", "other", "minimum"]},
            "SQL Server membership discovery changed first-use order or repeated a parameter name")
    cases = [
        (select + "amount IN (-7, 2, NULL)", {}, [2, 7]),
        (select + "amount NOT IN (-7, 2)", {}, [1, 3, 4, 5]),
        (select + "amount NOT IN (-7, NULL)", {}, []),
        (select + "amount NOT IN (7, {{unknown}})", binding(unknown=None), []),
        (select + "amount IN (NULL)", {}, []),
        (select + "(amount NOT IN (-7, NULL) OR id = 6) AND id > 0", {}, [6]),
        (select + grouped, binding(minimum=1, other=2, unknown=None, value=-7), [7]),
        (select + f"label IN ({quoted}, {{{{other}}}}, NULL)", binding(other="maximum"), [2, 5, 7]),
        (select + f"id IN ({max_list})", {}, list(range(1, 8))),
        (date_select + "calendar_day IN ('2024-02-29', {{other_day}}, NULL)", binding(other_day="2024-03-01"), [2, 3, 4]),
        (date_select + "calendar_day IN (NULL, {{unknown}})", binding(unknown=None), []),
        (date_select + "observed_at NOT IN (NULL)", {}, []),
    ]
    for index, (sql, arguments, ids) in enumerate(cases, start=1):
        verify_select_id_rows(request, export, sql + " ORDER BY id;", arguments, ids,
                              f"SQL Server membership predicate {index}")

    invalid = [
        (select + "amount IN ()", {}),
        (select + "amount NOT IN (1,)", {}),
        (select + "amount IN (SELECT id FROM fixture.predicates)", {}),
        (select + f"id IN ({max_list}, 17)", {}),
        (select + "amount IN (1 + 2)", {}),
        (select + "amount IN ('-7')", {}),
        (select + "amount IN ({{other}})", binding(other="-7")),
        (select + "label NOT IN ({{other}})", binding(other=2)),
        (date_select + "calendar_day IN ('2024-02-29', {{other_day}})", binding(other_day="2023-02-29")),
    ]
    for index, (sql, arguments) in enumerate(invalid, start=1):
        require(request("query", sql=sql, expected=False, **arguments) == {"native_read_issue": {"code": "syntax_error"}},
                f"SQL Server membership rejection case {index} did not fail closed")
        for format_name in ("csv", "jsonl"):
            export(format_name, expected=False, no_frames=True, sql=sql, **arguments)


def verify_count_aggregates(request, export):
    relation = " FROM fixture.predicates"
    filtered = "SELECT COUNT(*) AS total, COUNT_BIG(p.amount) AS amounts" + relation + " AS p"
    filter_sql = filtered + " WHERE p.amount IN ({{entry}}, 2, NULL);"
    require(request("query", sql=filter_sql) == {"required_parameters": ["entry"]},
            "SQL Server aggregate filter changed parameter discovery")

    count_columns = [f"slot_{index}" for index in range(1, 17)]
    projection = ", ".join(f"COUNT(*) AS {alias}" for alias in count_columns)
    cases = [
        ("SELECT COUNT(*), COUNT_BIG(amount)" + relation, {}, ["count", "count_big"], [(7, 6)]),
        ("SELECT COUNT(p.amount) AS [not]]null], COUNT_BIG(*) AS total" + relation + " AS p",
         {}, ["not]null", "total"], [(6, 7)]),
        (filter_sql, {"parameters": {"entry": {"kind": "integer", "text": "-7"}}}, ["total", "amounts"], [(2, 2)]),
        (filtered + " WHERE p.amount IS NULL", {}, ["total", "amounts"], [(1, 0)]),
        (filtered + " WHERE p.id = 99", {}, ["total", "amounts"], [(0, 0)]),
        ("SELECT TOP 0 COUNT(*), COUNT_BIG(amount)" + relation, {}, ["count", "count_big"], []),
        ("SELECT TOP (2) COUNT(*), COUNT_BIG(amount)" + relation, {}, ["count", "count_big"], [(7, 6)]),
        ("SELECT " + projection + relation, {}, count_columns, [(7,) * 16]),
        ("SELECT COUNT_BIG(*) AS source_rows FROM fixture.export_row_boundary", {}, ["source_rows"], [(100001,)]),
        ("SELECT COUNT(public_note) AS visible FROM fixture.column_scope", {}, ["visible"], [(1,)]),
    ]
    for index, (sql, arguments, columns, rows) in enumerate(cases, start=1):
        verify_select_rows(request, export, sql, arguments, columns, rows, f"SQL Server aggregate {index}")

    invalid = [
        "SELECT COUNT_BIG(1)" + relation,
        "SELECT id, COUNT_BIG(*)" + relation,
        "SELECT COUNT(*)" + relation + " GROUP BY amount",
        "SELECT COUNT(*)" + relation + " HAVING COUNT(*) > 0",
        "SELECT COUNT(*) AS total" + relation + " ORDER BY total",
        "SELECT COUNT((SELECT id FROM fixture.predicates))" + relation,
        "SELECT COUNT(p.*)" + relation + " AS p",
        "SELECT COUNT(*) AS total, COUNT_BIG(*) AS TOTAL" + relation,
        "SELECT " + projection + ", COUNT(*) AS slot_17" + relation,
        "SELECT COUNT(private_note) FROM fixture.column_scope",
        "SELECT COUNT(*) FROM dbo.ungranted",
        "SELECT COUNT(*) FROM fixture.public_events",
    ]
    for index, sql in enumerate(invalid, start=1):
        require(request("query", sql=sql, expected=False) == {"native_read_issue": {"code": "syntax_error"}},
                f"SQL Server aggregate rejection case {index} did not fail closed")
        for format_name in ("csv", "jsonl"):
            export(format_name, expected=False, no_frames=True, sql=sql)


def verify_grouped_count_aggregates(request, export):
    fields = "p.amount, COUNT(*) AS total, COUNT_BIG(p.label) AS named"
    relation = " FROM fixture.parameter_rows AS p"
    grouped = " GROUP BY p.amount"
    columns = ["amount", "total", "named"]
    baseline = "SELECT " + fields + relation
    quoted = "N'" + PREDICATE_TEXT.replace("'", "''") + "'"
    bound = baseline + " WHERE p.amount >= {{minimum}} OR p.amount IS NULL" + grouped + " ORDER BY total DESC;"
    require(request("query", sql=bound) == {"required_parameters": ["minimum"]},
            "SQL Server grouped aggregate changed filter parameter discovery")
    cases = [
        (baseline + grouped, {}, columns, [(None, 1, 0), (-7, 3, 3), (0, 1, 1), (7, 1, 1)]),
        ("SELECT TOP (3) " + fields + relation + grouped + " ORDER BY total DESC;",
         {}, columns, [(-7, 3, 3), (None, 1, 0), (0, 1, 1)]),
        ("SELECT TOP 0 " + fields + relation + grouped, {}, columns, []),
        (bound, {"parameters": {"minimum": {"kind": "integer", "text": "0"}}},
         columns, [(None, 1, 0), (0, 1, 1), (7, 1, 1)]),
        (baseline + " WHERE p.id = 99" + grouped, {}, columns, []),
        ("SELECT amount, small_code, COUNT_BIG(*) AS total, COUNT(label) AS named "
         "FROM fixture.predicates WHERE amount >= 0 OR amount IS NULL "
         "GROUP BY small_code, amount ORDER BY small_code DESC;",
         {}, ["amount", "small_code", "total", "named"], [(2, 7, 1, 1), (None, 6, 1, 1),
                                                         (9223372036854775807, 5, 1, 1), (7, 4, 1, 0), (0, 3, 1, 1)]),
        ("SELECT TOP (2) p.id, p.amount, p.small_code, COUNT(*) FROM fixture.predicates AS p "
         "GROUP BY p.small_code, p.id, p.amount ORDER BY id DESC;",
         {}, ["id", "amount", "small_code", "count"], [(7, 2, 7, 1), (6, None, 6, 1)]),
        ("SELECT TOP (2) amount, small_code, COUNT(*) AS total FROM fixture.predicates "
         "WHERE id IN (2, 3, 6) GROUP BY small_code, amount ORDER BY total DESC;",
         {}, ["amount", "small_code", "total"], [(None, 6, 1), (-7, 2, 1)]),
        ("SELECT label, COUNT_BIG(*) AS total FROM fixture.predicates "
         f"WHERE label = {quoted} OR label IS NULL GROUP BY label ORDER BY total DESC;",
         {}, ["label", "total"], [(PREDICATE_TEXT, 2), (None, 1)]),
    ]
    for index, (sql, arguments, names, rows) in enumerate(cases, start=1):
        verify_select_rows(request, export, sql, arguments, names, rows, f"SQL Server grouped aggregate {index}")

    shared_prefix = "SELECT body, COUNT(*) AS total FROM fixture.group_key_prefix GROUP BY body;"
    grid = request("query", sql=shared_prefix).get("grid", {})
    clipped = {"kind": "truncated", "text": "x" * 192 + "…"}
    require(grid.get("columns") == ["body", "total"] and grid.get("rows") == [
        [clipped, {"kind": "text", "text": "1"}], [clipped, {"kind": "text", "text": "2"}],
    ] and grid.get("more_rows") is False,
            "SQL Server grouped preview merged distinct keys that share its display prefix")
    first_key, second_key = "x" * 220 + "a", "x" * 220 + "b"
    raw, count = export("csv", sql=shared_prefix)
    require(count == 2 and list(csv.reader(io.StringIO(raw.decode("utf-8"), newline="")))
            == [["body", "total"], [first_key, "1"], [second_key, "2"]],
            "SQL Server grouped CSV did not preserve the complete distinct keys")
    raw, count = export("jsonl", sql=shared_prefix)
    require(count == 2 and [json.loads(line) for line in raw.splitlines()]
            == [{"body": first_key, "total": 1}, {"body": second_key, "total": 2}],
            "SQL Server grouped JSON Lines did not preserve the complete distinct keys")

    oversized = "SELECT body, COUNT(*) AS total FROM fixture.export_oversize GROUP BY body;"
    preview = request("query", sql=oversized).get("grid", {})
    rows = preview.get("rows", [])
    require(preview.get("columns") == ["body", "total"] and len(rows) == 1 and len(rows[0]) == 2
            and rows[0][0].get("kind") == "truncated" and rows[0][1] == {"kind": "text", "text": "1"},
            "SQL Server grouped preview did not clip the oversized key or changed its count")
    for format_name in ("csv", "jsonl"):
        raw, count = export(format_name, sql=oversized, expected=False)
        require(not raw and count is None, "SQL Server export emitted an oversized grouped key or success footer")

    invalid = [
        baseline,
        baseline + " GROUP BY p.amount, p.id",
        baseline + " GROUP BY p.id",
        baseline + " GROUP BY p.amount, p.amount",
        baseline + grouped + " ORDER BY p.label",
        baseline + grouped + " ORDER BY p.amount",
        baseline + grouped + " HAVING COUNT(*) > 0",
        "SELECT p.amount, COUNT(*) AS amount" + relation + grouped,
        "SELECT p.amount, COUNT(*) AS total, COUNT_BIG(*) AS TOTAL" + relation + grouped,
        "SELECT p.amount, COUNT(*)" + relation + " GROUP BY (SELECT p.amount)",
        "SELECT id, amount, small_code, label, COUNT(*) FROM fixture.predicates GROUP BY id, amount, small_code, label",
        "SELECT private_note, COUNT(*) FROM fixture.column_scope GROUP BY private_note",
    ]
    for index, sql in enumerate(invalid, start=1):
        require(request("query", sql=sql, expected=False) == {"native_read_issue": {"code": "syntax_error"}},
                f"SQL Server grouped aggregate rejection case {index} did not fail closed")
        for format_name in ("csv", "jsonl"):
            export(format_name, expected=False, no_frames=True, sql=sql)


def verify_distinct_count_aggregates(request, export):
    relation = " FROM fixture.parameter_rows"
    global_count = "SELECT COUNT(DISTINCT amount), COUNT_BIG(DISTINCT label), COUNT(*) AS total" + relation
    grouped = ("p.amount, COUNT(DISTINCT p.label) AS unique_labels, COUNT_BIG(DISTINCT p.marker) AS unique_markers"
               + relation + " AS p GROUP BY p.amount")
    bound = ("SELECT COUNT(DISTINCT p.label) AS unique_labels, COUNT_BIG(DISTINCT p.marker) AS unique_markers"
             + relation + " AS p WHERE p.amount IN ({{entry}}, NULL);")
    require(request("query", sql=bound) == {"required_parameters": ["entry"]},
            "SQL Server distinct count changed filter parameter discovery")
    group_columns = ["amount", "unique_labels", "unique_markers"]
    cases = [
        (global_count, {}, ["count", "count_big", "total"], [(3, 2, 6)]),
        (global_count + " WHERE amount IS NULL", {}, ["count", "count_big", "total"], [(0, 0, 1)]),
        (global_count + " WHERE id = 99", {}, ["count", "count_big", "total"], [(0, 0, 0)]),
        (bound, {"parameters": {"entry": {"kind": "integer", "text": "-7"}}},
         ["unique_labels", "unique_markers"], [(2, 2)]),
        ("SELECT COUNT(DISTINCT body) AS unique_bodies FROM fixture.group_key_prefix",
         {}, ["unique_bodies"], [(2,)]),
        ("SELECT " + grouped, {}, group_columns, [(None, 0, 1), (-7, 2, 2), (0, 1, 1), (7, 1, 1)]),
        ("SELECT TOP (2) " + grouped + " ORDER BY unique_labels DESC;",
         {}, group_columns, [(-7, 2, 2), (0, 1, 1)]),
        ("SELECT TOP 0 " + grouped, {}, group_columns, []),
    ]
    for index, (sql, arguments, columns, rows) in enumerate(cases, start=1):
        verify_select_rows(request, export, sql, arguments, columns, rows, f"SQL Server distinct count {index}")

    invalid = [
        "SELECT DISTINCT amount" + relation,
        "SELECT COUNT(DISTINCT *)" + relation,
        "SELECT p.amount, COUNT_BIG(DISTINCT p.*)" + relation + " AS p GROUP BY p.amount",
        "SELECT COUNT(DISTINCT amount + 0)" + relation,
        "SELECT COUNT_BIG(DISTINCT amount, label)" + relation,
        "SELECT COUNT(DISTINCT private_note) FROM fixture.column_scope",
        "SELECT COUNT_BIG(DISTINCT details) FROM fixture.long_keys",
    ]
    for index, sql in enumerate(invalid, start=1):
        require(request("query", sql=sql, expected=False) == {"native_read_issue": {"code": "syntax_error"}},
                f"SQL Server distinct count rejection case {index} did not fail closed")
        for format_name in ("csv", "jsonl"):
            export(format_name, expected=False, no_frames=True, sql=sql)


def verify_comparison_predicates(request, export):
    fields = ["id", "amount", "label"]
    fixture = {
        1: (-9223372036854775808, "minimum"),
        2: (-7, PREDICATE_TEXT),
        3: (0, "zero"),
        4: (7, None),
        5: (9223372036854775807, "maximum"),
        6: (None, "unknown amount"),
        7: (2, PREDICATE_TEXT),
    }
    quoted = "N'" + PREDICATE_TEXT.replace("'", "''") + "'"
    select = "SELECT [id], [amount], [label] FROM [fixture].[predicates]"
    cases = [
        ("[amount] >= -7 AND [amount] < 7 ORDER BY [id] DESC", [7, 3, 2]),
        ("[amount] > -7 AND [amount] <= 7 ORDER BY [id]", [3, 4, 7]),
        ("[amount]>=-9223372036854775808 AND [amount]<=9223372036854775807 AND [amount]!=0 ORDER BY [id]", [1, 2, 4, 5, 7]),
        ("[amount] <> 0 AND [amount] IS NOT NULL ORDER BY [id]", [1, 2, 4, 5, 7]),
        (f"[label] <> {quoted} ORDER BY [id]", [1, 3, 5, 6]),
        (f"[label] != {quoted} AND [amount] IS NOT NULL ORDER BY [id]", [1, 3, 5]),
        ("[amount] IS NULL AND [label] IS NOT NULL ORDER BY [id]", [6]),
        ("[amount] < 0 OR [amount] > 0 AND [label] IS NULL ORDER BY [id]", [1, 2, 4]),
        ("([amount] < 0 OR [amount] > 0) AND [label] IS NULL ORDER BY [id]", [4]),
        (f"([amount] < 0 AND [label] <> {quoted}) OR ([amount] IS NULL OR ([id] = 7 AND [label] = {quoted})) ORDER BY [id]", [1, 6, 7]),
    ]
    for index, (predicate, keys) in enumerate(cases, start=1):
        sql = f"{select} WHERE {predicate};"
        rows = [(key, *fixture[key]) for key in keys]
        grid = request("query", sql=sql).get("grid", {})
        cells = [[{"kind": "null", "text": ""} if value is None else {"kind": "text", "text": str(value)}
                  for value in row] for row in rows]
        require(grid.get("columns") == fields and grid.get("rows") == cells and grid.get("more_rows") is False
                and grid.get("hidden_columns") == 0,
                f"SQL Server comparison preview case {index} did not preserve exact typed rows")
        raw, count = export("jsonl", sql=sql)
        decoded = [json.loads(line) for line in raw.splitlines()]
        require(count == len(rows) and decoded == [dict(zip(fields, row)) for row in rows]
                and all(type(row["id"]) is int and (row["amount"] is None or type(row["amount"]) is int) for row in decoded),
                f"SQL Server comparison JSON Lines case {index} disagrees with preview or changes value types")
        raw, count = export("csv", sql=sql)
        require(count == len(rows) and list(csv.reader(io.StringIO(raw.decode("utf-8"), newline="")))
                == [fields, *[[r"\N" if value is None else str(value) for value in row] for row in rows]],
                f"SQL Server comparison CSV case {index} disagrees with preview")

    rejected = [
        f"{select} WHERE amount > -7 OR",
        f"{select} WHERE (amount > 0",
        f"{select} WHERE NOT (amount > 0 OR amount IS NULL)",
        f"{select} WHERE amount > 1.5",
        f"{select} WHERE amount != NULL",
        f"{select} WHERE amount >= N'0'",
        f"{select} WHERE label < N'zero'",
        f"{select} WHERE small_code >= 1",
        "SELECT id FROM fixture.parameter_rows WHERE single_value > 2",
    ]
    for index, sql in enumerate(rejected, start=1):
        result = request("query", sql=sql, expected=False)
        require(result.get("native_read_issue", {}).get("code") == "syntax_error",
                f"Unsupported SQL Server comparison case {index} did not fail closed")
        export("jsonl", sql=sql, expected=False)


def verify_between_predicates(request, export):
    numeric = "SELECT id FROM fixture.predicates WHERE "
    temporal = "SELECT id FROM fixture.temporal_predicates WHERE "
    grouped = ("SELECT p.id FROM fixture.predicates AS p "
               "WHERE (p.amount BETWEEN {{lower}} AND {{upper}} AND p.id <> 3) "
               "OR (p.id = {{outside}} AND p.amount NOT BETWEEN {{lower}} AND {{upper}})")

    def binding(**values):
        return {"parameters": {
            name: ({"kind": "null"} if value is None else
                   {"kind": "integer" if isinstance(value, int) else "text", "text": str(value)})
            for name, value in values.items()
        }}

    require(request("query", sql=grouped) == {"required_parameters": ["lower", "upper", "outside"]},
            "SQL Server range predicates changed parameter discovery order")
    cases = [
        (numeric + "amount BETWEEN -7 AND 2", {}, [2, 3, 7]),
        (numeric + "amount NOT BETWEEN -7 AND 2", {}, [1, 4, 5]),
        (numeric + "amount BETWEEN 2 AND -7", {}, []),
        (numeric + "amount NOT BETWEEN 2 AND -7", {}, [1, 2, 3, 4, 5, 7]),
        (numeric + "amount NOT BETWEEN NULL AND 2", {}, [4, 5]),
        (numeric + "amount NOT BETWEEN -7 AND {{upper}}", binding(upper=None), [1]),
        (numeric + "(amount BETWEEN NULL AND 2 OR id = 6) AND id > 0", {}, [6]),
        (grouped, binding(outside=5, upper=2, lower=-7), [2, 5, 7]),
        (temporal + "calendar_day BETWEEN '2024-02-29' AND '2024-03-01'", {}, [2, 3, 4]),
        (temporal + "calendar_day NOT BETWEEN {{lower}} AND '2024-02-29'", binding(lower=None), [4]),
        (temporal + "observed_at BETWEEN {{first}} AND {{last}}",
         binding(first="2024-02-29T12:34:56.1234567", last="2024-02-29T12:34:56.1234568"), [2, 3]),
    ]
    for index, (sql, arguments, ids) in enumerate(cases, start=1):
        verify_select_id_rows(request, export, sql + " ORDER BY id;", arguments, ids, f"SQL Server range predicate {index}")

    paged_range = (numeric + "amount NOT BETWEEN {{lower}} AND {{upper}} "
                   "ORDER BY id DESC OFFSET {{skip}} ROWS FETCH NEXT {{take}} ROWS ONLY;")
    require(request("query", sql=paged_range) == {"required_parameters": ["lower", "upper", "skip", "take"]},
            "SQL Server range and pagination did not discover bound parameters in order")
    paged_temporal = (temporal + "observed_at BETWEEN {{first}} AND {{last}} "
                      "ORDER BY id DESC OFFSET 1 ROW FETCH NEXT 1 ROW ONLY;")
    paged_cases = [
        (paged_range, binding(lower=None, upper=2, skip=1, take=1), [4],
         "SQL Server paginates rows surviving a range with a NULL bound"),
        (paged_temporal, binding(first="2024-02-29T12:34:56.1234567", last="2024-02-29T12:34:56.1234568"), [2],
         "SQL Server paginates a range of adjacent DATETIME2 values"),
    ]
    for sql, arguments, ids, description in paged_cases:
        verify_select_id_rows(request, export, sql, arguments, ids, description)

    invalid = [
        (numeric + "amount BETWEEN -7 AND", {}),
        (numeric + "amount NOT BETWEEN -7 OR 2", {}),
        (numeric + "amount BETWEEN -7 AND (1 + 1)", {}),
        (numeric + "amount BETWEEN id AND 2", {}),
        (numeric + "amount BETWEEN {{lower}} AND 2", binding(lower="-7")),
        (numeric + "label BETWEEN N'a' AND N'z'", {}),
        ("SELECT id FROM fixture.parameter_rows WHERE single_value BETWEEN 1 AND 2", {}),
        (temporal + "calendar_day BETWEEN '2023-02-29' AND '2024-03-01'", {}),
    ]
    for index, (sql, arguments) in enumerate(invalid, start=1):
        require(request("query", sql=sql, expected=False, **arguments) == {"native_read_issue": {"code": "syntax_error"}},
                f"SQL Server range rejection case {index} did not fail closed")
        for format_name in ("csv", "jsonl"):
            export(format_name, expected=False, no_frames=True, sql=sql, **arguments)
    return {"matching": len(cases) + len(paged_cases), "rejected": len(invalid)}


def verify_like_predicates(request, export):
    select = "SELECT id, label FROM fixture.predicates"
    parameterized = select + " WHERE label LIKE {{pattern}}"
    bound = select + " WHERE label LIKE {{pattern}} AND label NOT LIKE {{excluded}} ORDER BY id"
    pattern = PREDICATE_TEXT.replace("çağrı", "çağr_") + "%"
    literal = "N'" + pattern.replace("'", "''") + "'"
    matches = [(2, PREDICATE_TEXT), (7, PREDICATE_TEXT)]
    other = [(1, "minimum"), (3, "zero"), (5, "maximum"), (6, "unknown amount")]

    def binding(pattern):
        return {"kind": "text", "text": pattern}

    def check(sql, fields, rows, **parameters):
        preview = request("query", sql=sql, **parameters)
        grid = preview.get("grid", {})
        require("required_parameters" not in preview and grid.get("columns") == fields
                and grid.get("rows") == [[{"kind": "text", "text": str(cell)} for cell in row] for row in rows]
                and grid.get("more_rows") is False and grid.get("hidden_columns") == 0,
                "SQL Server LIKE preview changed matching rows, columns or order")
        raw, count = export("csv", sql=sql, **parameters)
        require(count == len(rows) and list(csv.reader(io.StringIO(raw.decode("utf-8"), newline="")))
                == [fields, *[[str(cell) for cell in row] for row in rows]],
                "SQL Server LIKE CSV did not preserve the matching rows and columns")
        raw, count = export("jsonl", sql=sql, **parameters)
        decoded = [json.loads(line) for line in raw.splitlines()]
        require(count == len(rows) and decoded == [dict(zip(fields, row)) for row in rows]
                and all(type(record[field]) is type(cell)
                        for record, row in zip(decoded, rows) for field, cell in zip(fields, row)),
                "SQL Server LIKE JSON Lines changed result values, types or order")

    fields = ["id", "label"]
    check(f"{select} WHERE label LiKe {literal} ORDER BY id", fields, matches)
    check(f"{select} WHERE label NOT LIKE {literal} ORDER BY id DESC", fields, list(reversed(other)))
    check(f"{select} WHERE label NOT LIKE N'%max%' AND amount IS NULL ORDER BY id", fields, [other[-1]])
    check("SELECT [row]]id], note FROM [odd.schema].[literal]]table] WHERE note LIKE '100[%][_]ok' ORDER BY [row]]id]",
          ["row]id", "note"], [(1, "100%_ok")])
    require(request("query", sql=bound) == {"required_parameters": ["pattern", "excluded"]},
            "SQL Server LIKE did not discover the pattern bindings in order")
    check(parameterized + " ORDER BY id", fields, matches, parameters={"pattern": binding(pattern)})
    check(bound, fields, [other[0], other[-1]], parameters={"excluded": binding("%max%"), "pattern": binding("%m%")})
    for operator in ("LIKE", "NOT LIKE"):
        check(select + f" WHERE label {operator} " + "{{pattern}}", fields, [],
              parameters={"pattern": {"kind": "null"}})

    # Unicode LIKE patterns are capped at 8,000 bytes in SQL Server. ASCII
    # separates the 4,000 UTF-16 unit bound from the 4,096 UTF-8 byte bound.
    boundary = "x" * 3999 + "%"
    check(parameterized, fields, [], parameters={"pattern": binding(boundary)})
    rejected = [
        (f"{select} WHERE amount LIKE N'7%'", {}),
        (f"{select} WHERE label LIKE 7", {}),
        (f"{select} WHERE label LIKE NULL", {}),
        (f"{select} WHERE label LIKE label", {}),
        (f"{select} WHERE label LIKE N'x%' ESCAPE N'!'", {}),
        (f"{select} WHERE label LIKE N'{boundary}x'", {}),
        (parameterized, {"parameters": {"pattern": binding(boundary + "x")}}),
        (parameterized, {"parameters": {"pattern": {"kind": "integer", "text": "7"}}}),
    ]
    for index, (sql, parameters) in enumerate(rejected, start=1):
        result = request("query", sql=sql, expected=False, **parameters)
        require(result.get("native_read_issue", {}).get("code") == "syntax_error"
                and "required_parameters" not in result and "grid" not in result,
                f"SQL Server unsupported LIKE case {index} did not fail closed")
        for format_name in ("csv", "jsonl"):
            export(format_name, expected=False, no_frames=True, sql=sql, **parameters)


def verify_top(request, export):
    cases = [
        ("SELECT TOP (0) id, label FROM fixture.events ORDER BY id", ["id", "label"], []),
        ("SELECT TOP (000001) id FROM fixture.many WHERE id > 2 ORDER BY id", ["id"], [3]),
        ("SELECT TOP 2 id FROM fixture.many ORDER BY id DESC", ["id"], [205, 204]),
    ]
    for limit in (199, 200, 201):
        cases.append((f"SELECT TOP ({limit}) id FROM fixture.many ORDER BY id", ["id"], list(range(1, limit + 1))))

    def verify_preview(sql, headers, keys):
        grid = request("query", sql=sql).get("grid", {})
        require(grid.get("columns") == headers and grid.get("hidden_columns") == 0
                and grid.get("more_rows") is (len(keys) > 200)
                and grid.get("rows") == [[{"kind": "text", "text": str(key)}] for key in keys[:200]],
                "SQL Server TOP preview changed row order, headers or the clipped indicator")

    for sql, headers, keys in cases:
        verify_preview(sql, headers, keys)
        raw, count = export("csv", sql=sql)
        require(count == len(keys) and list(csv.reader(io.StringIO(raw.decode("utf-8"), newline="")))
                == [headers, *[[str(key)] for key in keys]], "SQL Server TOP CSV ignored the query limit or omitted its header")
        raw, count = export("jsonl", sql=sql)
        require(count == len(keys) and (bool(raw) == bool(keys))
                and [json.loads(line) for line in raw.splitlines()] == [{"id": key} for key in keys],
                "SQL Server TOP JSON Lines changed the ordered rows or terminal count")

    boundary_sql = "SELECT TOP (100000) id FROM fixture.export_row_boundary ORDER BY id"
    verify_preview(boundary_sql, ["id"], range(1, 100001))
    raw, count = export("jsonl", sql=boundary_sql)
    lines = raw.splitlines()
    require(count == 100000 and len(lines) == count
            and all(json.loads(line) == {"id": key} for key, line in enumerate(lines, start=1)),
            "SQL Server explicit TOP at the transfer limit did not export every ordered row")
    raw, count = export("jsonl", sql="SELECT id FROM fixture.export_row_boundary ORDER BY id", expected=False)
    require(bool(raw) and count is None, "SQL Server uncapped export exceeded the row limit with a successful footer")

    for index, top in enumerate(("2 PERCENT", "(2) WITH TIES", "(-1)", "+2", "(1+1)", "((2))", "()",
                                 "(2.0)", "(@count)", "(0000002)", "100001", "(100001)"), start=1):
        sql = f"SELECT TOP {top} id FROM fixture.many ORDER BY id"
        result = request("query", sql=sql, expected=False)
        require(result.get("native_read_issue", {}).get("code") == "syntax_error",
                f"Unsupported SQL Server TOP case {index} did not fail closed")
        export("jsonl", sql=sql, expected=False)


def verify_offset_fetch(request, export):
    plain = "SELECT id FROM fixture.many"
    bound = plain + (" WHERE id >= {{minimum}} ORDER BY id DESC "
                     "OFFSET {{skip}} ROWS FETCH NEXT {{take}} ROWS ONLY;")
    grouped = ("SELECT p.amount, COUNT(*) AS total, COUNT_BIG(p.label) AS named "
               "FROM fixture.parameter_rows AS p GROUP BY p.amount ORDER BY total DESC")
    group_bound = grouped + " OFFSET {{skip}} ROWS FETCH NEXT {{take}} ROWS ONLY;"

    def binding(**values):
        return {"parameters": {name: {"kind": "integer", "text": str(value)} for name, value in values.items()}}

    require(request("query", sql=bound) == {"required_parameters": ["minimum", "skip", "take"]},
            "SQL Server pagination changed parameter discovery order")
    require(request("query", sql=group_bound) == {"required_parameters": ["skip", "take"]},
            "SQL Server grouped pagination changed parameter discovery order")

    cases = [
        (plain + " ORDER BY id OFFSET 2 ROWS FETCH NEXT 3 ROWS ONLY;", {}, [3, 4, 5]),
        (plain + " ORDER BY id DESC OFFSET 0 ROWS FETCH NEXT 2 ROWS ONLY;", {}, [205, 204]),
        (plain + " ORDER BY id OFFSET 204 ROWS FETCH NEXT 5 ROWS ONLY;", {}, [205]),
        (plain + " ORDER BY id OFFSET 205 ROWS FETCH NEXT 5 ROWS ONLY;", {}, []),
        (plain + " ORDER BY id OFFSET 203 ROWS;", {}, [204, 205]),
        (plain + " ORDER BY id OFFSET 2 ROWS FETCH NEXT 100000 ROWS ONLY;", {}, list(range(3, 206))),
        (bound, binding(take=2, minimum=200, skip=1), [204, 203]),
    ]
    for index, (sql, arguments, ids) in enumerate(cases, start=1):
        verify_select_id_rows(request, export, sql, arguments, ids, f"SQL Server pagination case {index}")

    boundary = "SELECT id FROM fixture.export_row_boundary ORDER BY id"
    boundary_cases = [
        (boundary + " OFFSET 0 ROWS FETCH NEXT 100000 ROWS ONLY", range(1, 100001), "SQL Server fetch at the transfer limit"),
        (boundary + " OFFSET 100000 ROWS", [100001], "SQL Server final row at the maximum offset"),
    ]
    for sql, ids, description in boundary_cases:
        verify_select_id_rows(request, export, sql, {}, ids, description)
    for format_name in ("csv", "jsonl"):
        raw, count = export(format_name, sql=boundary + " OFFSET 0 ROWS", expected=False)
        require(bool(raw) and count is None, "SQL Server offset-only export exceeded the transfer limit with a successful footer")

    columns = ["amount", "total", "named"]
    grouped_cases = [
        (grouped + " OFFSET 1 ROWS FETCH NEXT 2 ROWS ONLY;", {}, [(None, 1, 0), (0, 1, 1)],
         "SQL Server offset after grouped ordering"),
        (group_bound, binding(skip=2, take=2), [(0, 1, 1), (7, 1, 1)], "SQL Server bound grouped pagination"),
    ]
    for sql, arguments, rows, description in grouped_cases:
        verify_select_rows(request, export, sql, arguments, columns, rows, description)

    invalid = [
        ("SELECT TOP (3) id FROM fixture.many ORDER BY id OFFSET 1 ROWS FETCH NEXT 2 ROWS ONLY;", {}),
        (plain + " OFFSET 1 ROWS FETCH NEXT 2 ROWS ONLY;", {}),
        (plain + " ORDER BY id OFFSET 0 ROWS FETCH NEXT 0 ROWS ONLY;", {}),
        (plain + " ORDER BY id OFFSET 1.5 ROWS FETCH NEXT 2 ROWS ONLY;", {}),
        (plain + " ORDER BY id OFFSET 100001 ROWS;", {}),
        (plain + " ORDER BY id OFFSET 0 ROWS FETCH NEXT 100001 ROWS ONLY;", {}),
        (bound, binding(minimum=200, skip=1, take=0)),
        (bound, {"parameters": {**binding(minimum=200, skip=1)["parameters"], "take": {"kind": "text", "text": "2"}}}),
    ]
    for index, (sql, arguments) in enumerate(invalid, start=1):
        require(request("query", sql=sql, expected=False, **arguments) == {"native_read_issue": {"code": "syntax_error"}},
                f"SQL Server pagination rejection case {index} did not fail closed")
        for format_name in ("csv", "jsonl"):
            export(format_name, expected=False, no_frames=True, sql=sql, **arguments)
    return {"matching": len(cases) + len(boundary_cases) + len(grouped_cases), "rejected": len(invalid)}


def verify_parameters(request, export):
    table = "fixture.parameter_rows"
    text_sql = (f"SELECT id, amount, label FROM {table} WHERE amount >= {{{{z_bound}}}} AND label = {{{{a_text}}}} "
                f"AND amount <= {{{{z_bound}}}} AND marker = N'{PARAMETER_MARKER}' ORDER BY id;")
    discovery = request("query", sql=text_sql)
    require(discovery == {"required_parameters": ["z_bound", "a_text"]},
            "SQL Server parameter discovery changed order, repeated a name or inspected a quoted literal")
    export("jsonl", expected=False, no_frames=True, sql=text_sql)

    def value(kind, text):
        return {"kind": kind, "text": text}

    def check(sql, headers, rows, **binding):
        def text(cell):
            return str(cell).lower() if type(cell) is bool else str(cell)

        preview = request("query", sql=sql, **binding)
        grid = preview.get("grid", {})
        require("required_parameters" not in preview and grid.get("columns") == headers
                and grid.get("rows") == [[{"kind": "null", "text": ""} if cell is None else {"kind": "text", "text": text(cell)}
                                         for cell in row] for row in rows]
                and grid.get("more_rows") is False and grid.get("hidden_columns") == 0,
                "SQL Server bound preview changed the expected rows or types")
        raw, count = export("jsonl", sql=sql, **binding)
        decoded = [json.loads(line) for line in raw.splitlines()]
        require(count == len(rows) and decoded == [dict(zip(headers, row)) for row in rows]
                and all(type(record[name]) is type(cell) for record, row in zip(decoded, rows) for name, cell in zip(headers, row)),
                "SQL Server bound JSON Lines output changed row values or types")
        raw, count = export("csv", sql=sql, **binding)
        require(count == len(rows) and list(csv.reader(io.StringIO(raw.decode("utf-8"), newline="")))
                == [headers, *[[r"\N" if cell is None else text(cell) for cell in row] for row in rows]],
                "SQL Server bound CSV output changed rows or headers")

    # Reverse value-map order while keeping first occurrence as the discovery order.
    parameters = {"a_text": value("text", PARAMETER_TEXT), "z_bound": value("integer", "-7")}
    check(text_sql, ["id", "amount", "label"], [(1, -7, PARAMETER_TEXT)], parameters=parameters)
    literal_sql = f"SELECT id, marker FROM {table} WHERE id = 1 AND marker = N'{PARAMETER_MARKER}'"
    check(literal_sql, ["id", "marker"], [(1, PARAMETER_MARKER)])
    typed_projection = f"SELECT id, flag, single_value, double_value FROM {table}"
    check(typed_projection + " WHERE flag = {{flag}} AND single_value = {{sample}} AND double_value != {{other}} ORDER BY id",
          ["id", "flag", "single_value", "double_value"], [(1, True, 1.5, 2.25)],
          parameters={"flag": value("boolean", "true"), "sample": value("real", "1.5000000000000002"), "other": value("real", "4.25")})
    check(typed_projection + " WHERE flag <> {{flag}} AND double_value = {{sample}} AND single_value != {{other}} ORDER BY id",
          ["id", "flag", "single_value", "double_value"], [(2, False, -1.5, 2.25)],
          parameters={"flag": value("boolean", "true"), "sample": value("real", "2.25"), "other": value("real", "1.5")})
    numeric = f"SELECT id, amount FROM {table}"
    check(numeric + " WHERE amount IS NULL", ["id", "amount"], [(4, None)])
    for operator in ("=", "<>"):
        check(numeric + " WHERE amount " + operator + " {{unknown}}", ["id", "amount"], [],
              parameters={"unknown": {"kind": "null"}})
    grouped_sql = (f"SELECT e.id,e.amount FROM {table} AS e "
                   "WHERE (e.amount >= {{limit}} AND e.amount <= {{limit}}) "
                   "OR (e.amount = {{unknown}} OR e.amount IS NULL) ORDER BY e.id")
    require(request("query", sql=grouped_sql) == {"required_parameters": ["limit", "unknown"]},
            "SQL Server Boolean groups changed discovery or repeated a parameter name")
    check(grouped_sql, ["id", "amount"], [(1, -7), (4, None), (5, -7), (6, -7)],
          parameters={"unknown": {"kind": "null"}, "limit": value("integer", "-7")})

    invalid = [
        (text_sql, {"z_bound": parameters["z_bound"]}),
        (text_sql, {**parameters, "extra": value("integer", "17")}),
        (text_sql, {**parameters, "z_bound": value("text", "-7")}),
        (text_sql, {**parameters, "a_text": value("integer", "-7")}),
        (literal_sql, {"literal_only": value("text", PARAMETER_MARKER)}),
        (typed_projection + " WHERE flag = {{value}}", {"value": value("text", "true")}),
        (typed_projection + " WHERE flag = {{value}}", {"value": value("boolean", "TRUE")}),
        (typed_projection + " WHERE single_value = {{value}}", {"value": value("real", "3.5e38")}),
        (typed_projection + " WHERE double_value = {{value}}", {"value": value("real", "NaN")}),
        (typed_projection + " WHERE double_value < {{value}}", {"value": value("real", "2.25")}),
        (numeric + " WHERE amount >= {{value}}", {"value": {"kind": "null"}}),
        (f"SELECT TOP ({{{{value}}}}) id FROM {table}", None),
        (f"SELECT {{{{value}}}} FROM {table}", None),
        (f"SELECT id FROM {table} ORDER BY {{{{value}}}}", None),
    ]
    for index, (sql, values) in enumerate(invalid, start=1):
        binding = {"parameters": values} if values is not None else {}
        reply = request("query", expected=False, sql=sql, **binding)
        require(reply.get("native_read_issue", {}).get("code") == "syntax_error"
                and "required_parameters" not in reply and "grid" not in reply,
                f"SQL Server invalid parameter case {index} was accepted")
        export("jsonl", expected=False, no_frames=True, sql=sql, **binding)

    duplicate = '{"value":{"kind":"integer","text":"-7"},"value":{"kind":"integer","text":"-7"}}'
    sql = numeric + " WHERE amount = {{value}}"
    require(request("query", expected=False, sql=sql, raw_parameters=duplicate) == {"error": "Invalid database request."},
            "SQL Server preview accepted duplicate parameter bindings")
    export("csv", expected=False, no_frames=True, sql=sql, raw_parameters=duplicate)


def verify_row_edits(driver, reader, folder, execute, admin_password, writer_password):
    edit_source = {**reader, "user": "codeyard_writer", "password": writer_password}
    relation = {"schema": "fixture", "name": "editable", "kind": "table"}
    overlay = folder / "policy-mount"
    overlay.mkdir(mode=0o700)

    allow = write_policy(folder / "write-policy.json", reader["port"], "staging")
    deny = write_policy(folder / "deny-policy.json", reader["port"], "production")

    def edit(stage, submitted, *, item=relation, policy=allow, supplemental_only=False, supplemental=None):
        operation = f"native-sqlserver-row-{stage}"
        command = [driver, f"--native-protocol={PROTOCOL}", operation]
        environment = None
        if supplemental_only:
            environment = {**os.environ, "CODEYARD_DATABASE_POLICY": str(policy)}
        else:
            command = policy_command(overlay, policy, command, supplemental=supplemental)
        payload = {"operation": operation, "source": {**edit_source, "read_only": stage == "review"},
                   "object": item, "native_sqlserver_edit": submitted}
        result = subprocess.run(command, input=json.dumps(payload).encode(), capture_output=True, env=environment, timeout=30)
        require(all(secret.encode() not in result.stdout + result.stderr for secret in (reader["password"], writer_password, admin_password)),
                "SQL Server row edit exposed a fixture credential")
        require(result.stdout.startswith(BANNER), "SQL Server row edit did not start in the machine policy fixture")
        reply = json.loads(result.stdout[len(BANNER):])
        require("native_sqlserver_edit" not in reply or result.returncode == 0,
                "SQL Server row edit returned a success receipt with a failure status")
        return reply

    def read_rows():
        data = execute("""
SELECT CONCAT(id,'|',quantity,'|',[qty]] --],'|',drift_marker,'|',COALESCE(note,N'<NULL>'),'|',
              CONVERT(varchar(64),payload,2),'|',CONVERT(varchar(16),CONVERT(binary(8),rv),2))
FROM fixture.editable ORDER BY id;
GO
""", reader["user"], reader["password"])
        rows = [line.strip().split("|") for line in data.decode("utf-8").splitlines() if line.strip()]
        require(len(rows) == 2 and [row[0] for row in rows] == ["1", "2"]
                and all(len(row) == 7 and re.fullmatch("[0-9A-Fa-f]{16}", row[6]) for row in rows),
                "Independent SQL Server reader returned an invalid edit witness")
        return rows

    def drift():
        execute("UPDATE codeyard_fixture.fixture.editable SET drift_marker=drift_marker+1 WHERE id=1;\nGO\n",
                "sa", admin_password)

    def draft(row, *, column="quantity", before_index=1, after="11"):
        return {"environment": "staging", "key_column": "id", "column": column, "rowversion_column": "rv",
                "key": row[0], "before": row[before_index], "after": after, "rowversion": row[6].lower()}

    def review(row, escaped_column="[quantity]"):
        result = edit("review", row)
        receipt = result.get("native_sqlserver_edit", {})
        statement = (f"UPDATE [fixture].[editable] SET {escaped_column}=@value "
                     f"OUTPUT INSERTED.[id],INSERTED.{escaped_column},INSERTED.[rv] "
                     "WHERE [id]=@key AND [rv]=@rowversion")
        require(set(receipt) == {"digest", "statement"} and re.fullmatch("[0-9a-f]{64}", receipt["digest"])
                and receipt["statement"] == statement,
                "SQL Server did not return a bound review for the exact target")
        return {**row, "digest": receipt["digest"]}

    def expect_issue(reply, code):
        require(reply.get("native_sqlserver_edit_issue") == {"code": code} and "native_sqlserver_edit" not in reply,
                f"SQL Server row edit did not report {code}")

    before_review = read_rows()
    require(before_review[0][:6] == ["1", "10", "20", "30", "<NULL>", "00FF80A527"],
            "Incorrect initial SQL Server edit fixture")
    missing_machine = edit("review", draft(before_review[0]), supplemental_only=True)
    require(missing_machine.get("policy_denied") is True, "Supplemental SQL Server policy unexpectedly authorized a write")
    drift()
    expect_issue(edit("review", draft(before_review[0])), "stale")

    current = read_rows()
    reviewed = review(draft(current[0]))
    require(read_rows() == current, "SQL Server review changed database rows")
    denial = edit("apply", reviewed, policy=deny)
    require(denial.get("policy_denied") is True and read_rows() == current,
            "SQL Server ignored its protected production classification")
    denial = edit("apply", reviewed, supplemental=deny)
    require(denial.get("policy_denied") is True and read_rows() == current,
            "SQL Server ignored a restrictive supplemental classification")
    execute("""
GO
CREATE TRIGGER fixture.edit_added_after_review ON fixture.editable AFTER UPDATE AS
BEGIN
    SET NOCOUNT ON;
    INSERT fixture.edit_trigger_witness(id) SELECT id FROM inserted;
END;
GO
""", "sa", admin_password, database="codeyard_fixture")
    try:
        require(read_rows() == current, "Adding the SQL Server trigger changed a reviewed row")
        expect_issue(edit("apply", reviewed), "unsupported")
        witnesses = execute("SELECT COUNT(*) FROM fixture.edit_trigger_witness;\nGO\n",
                            reader["user"], reader["password"], database="codeyard_fixture").strip()
        require(read_rows() == current and witnesses == b"0",
                "SQL Server applied an edit or fired a trigger added after approval was prepared")
    finally:
        execute("DROP TRIGGER fixture.edit_added_after_review;\nGO\n", "sa", admin_password, database="codeyard_fixture")
    drift()
    expect_issue(edit("apply", reviewed), "stale")
    after_drift = read_rows()
    require(after_drift[0][:6] == ["1", "10", "20", "32", "<NULL>", "00FF80A527"] and after_drift[1] == before_review[1],
            "A stale SQL Server apply changed the reviewed or unrelated row")

    reviewed = review(draft(after_drift[0]))
    result = edit("apply", reviewed)
    require(result.get("native_sqlserver_edit") == {"applied": True}, "SQL Server did not confirm the reviewed edit")
    updated = read_rows()
    require(updated[0][:6] == ["1", "11", "20", "32", "<NULL>", "00FF80A527"]
            and updated[0][6] != after_drift[0][6] and updated[1] == before_review[1],
            "Independent reader did not observe one exact update with NULL, binary and neighbor preserved")
    expect_issue(edit("apply", reviewed), "stale")

    quoted = review(draft(updated[0], column="qty] --", before_index=2, after="-9"), escaped_column="[qty]] --]")
    result = edit("apply", quoted)
    require(result.get("native_sqlserver_edit") == {"applied": True}, "SQL Server rejected a correctly quoted catalog column")
    final = read_rows()
    require(final[0][:6] == ["1", "11", "-9", "32", "<NULL>", "00FF80A527"] and final[1] == before_review[1],
            "Quoted SQL Server row edit touched a different cell or row")
    expect_issue(edit("review", draft(final[0], column="qty] = 0; --", before_index=2)), "unsupported")
    expect_issue(edit("review", draft(final[0], column="drift_marker", before_index=3)), "requires_review_privileges")

    def read_triggered():
        return execute("SELECT CONCAT(CONVERT(varchar(16),CONVERT(binary(8),rv),2),'|',quantity) FROM fixture.edit_triggered WHERE id=1;\nGO\n",
                       reader["user"], reader["password"]).decode("ascii").strip()

    triggered = read_triggered()
    require(re.fullmatch(r"[0-9A-Fa-f]{16}\|70", triggered), "Triggered table did not expose its initial fixture row")
    triggered_version, _ = triggered.split("|")
    blocked = {**draft(final[0]), "before": "70", "after": "71", "rowversion": triggered_version.lower()}
    expect_issue(edit("review", blocked, item={**relation, "name": "edit_triggered"}), "unsupported")
    require(read_rows() == final and read_triggered() == triggered, "Refused SQL Server operations changed the verified rows")
    verify_text_row_edits(edit, expect_issue, execute, reader["password"])
    verify_decimal_row_edits(edit, expect_issue, execute, reader["password"])
    verify_batch_row_edits(edit, expect_issue, execute, reader["password"])
    return True


def text_edit_snapshot(execute, reader_password, table):
    require(table in {"text_editable", "desktop_text_editable"}, "Unexpected SQL Server text edit fixture")
    data = execute(f"""
SELECT CONCAT(id,'|',COALESCE(CONVERT(varchar(48),CONVERT(varbinary(24),caption),2),'-'),'|',
              CONVERT(varchar(48),CONVERT(varbinary(24),required_caption),2),'|',CONVERT(varchar(16),CONVERT(binary(8),rv),2))
FROM fixture.{table} ORDER BY id;
SELECT CONVERT(varchar(16),@@DBTS,2);
GO
""", "codeyard_reader", reader_password).decode("ascii").splitlines()
    require(len(data) == 3 and re.fullmatch("[0-9a-fA-F]{16}", data[2]), "Invalid SQL Server text edit readback")
    pattern = r"([12])\|(-|(?:[0-9a-fA-F]{4}){0,12})\|((?:[0-9a-fA-F]{4}){0,12})\|([0-9a-fA-F]{16})"
    rows = []
    for key, line in enumerate(data[:2], start=1):
        match = re.fullmatch(pattern, line)
        require(match and int(match[1]) == key, "Invalid SQL Server text edit row witness")
        rows.append((key, None if match[2] == "-" else bytes.fromhex(match[2]), bytes.fromhex(match[3]), int(match[4], 16)))
    return rows, int(data[2], 16)


def verify_text_row_edits(edit, expect_issue, execute, reader_password):
    table = "text_editable"
    relation = {"schema": "fixture", "name": table, "kind": "table"}

    def snapshot():
        return text_edit_snapshot(execute, reader_password, table)

    def draft(rowversion, before, after, column="caption"):
        return {"environment": "staging", "key_column": "id", "column": column, "rowversion_column": "rv",
                "key": "1", "rowversion": f"{rowversion:016x}", "text_values": {"before": before, "after": after}}

    def text_bytes(value):
        return value.encode("utf-16-le") if value is not None else None

    rows, counter = snapshot()
    require(rows[0][1:3] == (text_bytes(TEXT_EDIT_INITIAL), text_bytes("required"))
            and rows[1][1:3] == (text_bytes("untouched"), text_bytes("neighbor")),
            "Incorrect SQL Server text edit fixture seed")
    for submitted, issue in (
        (draft(rows[0][3], TEXT_EDIT_INITIAL.rstrip(" "), TEXT_EDIT_APPROVED), "stale"),
        (draft(rows[0][3], TEXT_EDIT_INITIAL, "🚀" * 7), "unsupported"),
        (draft(rows[0][3], TEXT_EDIT_INITIAL, "x" * 4097), "invalid_request"),
        (draft(rows[0][3], "required", None, column="required_caption"), "unsupported"),
        ({**draft(rows[0][3], TEXT_EDIT_INITIAL, TEXT_EDIT_APPROVED), "before": "1", "after": "2"}, "invalid_request"),
    ):
        expect_issue(edit("review", submitted, item=relation), issue)
    require(snapshot() == (rows, counter), "Refused SQL Server text edits changed committed bytes or rowversion")

    before = TEXT_EDIT_INITIAL
    statement = ("UPDATE [fixture].[text_editable] SET [caption]=@value "
                 "OUTPUT INSERTED.[id],CONVERT(varbinary(8000),INSERTED.[caption]),INSERTED.[rv] "
                 "WHERE [id]=@key AND [rv]=@rowversion")
    for after in (TEXT_EDIT_APPROVED, "", None, "restored "):
        submitted = draft(rows[0][3], before, after)
        reviewed = edit("review", submitted, item=relation).get("native_sqlserver_edit", {})
        require(set(reviewed) == {"digest", "statement"} and re.fullmatch("[0-9a-f]{64}", reviewed["digest"])
                and reviewed["statement"] == statement and snapshot() == (rows, counter),
                "SQL Server did not review the bound text edit without changing the row")
        approved = {**submitted, "digest": reviewed["digest"]}
        if after == TEXT_EDIT_APPROVED:
            tampered = {**approved, "text_values": {"before": before, "after": after.rstrip(" ")}}
            expect_issue(edit("apply", tampered, item=relation), "stale")
            require(snapshot() == (rows, counter), "SQL Server applied text different from the approved value")
        result = edit("apply", approved, item=relation)
        require(result.get("native_sqlserver_edit") == {"applied": True}, "SQL Server did not confirm the reviewed text edit")
        changed, next_counter = snapshot()
        # The counter takes one or two steps per UPDATE (see advanced_once); the version of the edited row is the counter.
        require(advanced_once(counter, next_counter) and changed == [(1, text_bytes(after), rows[0][2], next_counter), rows[1]],
                "SQL Server reviewed text edit changed neighboring bytes or did not preserve the exact nullable value")
        expect_issue(edit("apply", approved, item=relation), "stale")
        require(snapshot() == (changed, next_counter), "Replayed SQL Server text edit advanced rowversion")
        before, rows, counter = after, changed, next_counter


def decimal_edit_snapshot(execute, reader_password, table):
    require(table in {"decimal_editable", "desktop_decimal_editable"}, "Unexpected SQL Server decimal edit fixture")
    lines = execute(f"""
SELECT CONCAT(id,'|',COALESCE(CONVERT(varchar(41),amount),'-'),'|',
              CONVERT(varchar(41),required_amount),'|',CONVERT(varchar(16),CONVERT(binary(8),rv),2))
FROM fixture.{table} ORDER BY id;
SELECT CONVERT(varchar(16),@@DBTS,2);
GO
""", "codeyard_reader", reader_password).decode("ascii").splitlines()
    require(len(lines) == 3 and re.fullmatch("[0-9a-fA-F]{16}", lines[2]), "Invalid SQL Server decimal edit readback")
    pattern = r"([12])\|(-|-?[0-9]{1,30}\.[0-9]{8})\|(-?[0-9]{1,7}\.[0-9]{2})\|([0-9a-fA-F]{16})"
    rows = []
    for key, line in enumerate(lines[:2], start=1):
        match = re.fullmatch(pattern, line)
        require(match and int(match[1]) == key, "Invalid SQL Server decimal edit row witness")
        rows.append((key, None if match[2] == "-" else match[2], match[3], int(match[4], 16)))
    return rows, int(lines[2], 16)


def verify_decimal_row_edits(edit, expect_issue, execute, reader_password):
    table = "decimal_editable"
    relation = {"schema": "fixture", "name": table, "kind": "table"}

    def snapshot():
        return decimal_edit_snapshot(execute, reader_password, table)

    def draft(rowversion, before, after, column="amount"):
        return {"environment": "staging", "key_column": "id", "column": column, "rowversion_column": "rv",
                "key": "1", "rowversion": f"{rowversion:016x}", "decimal_values": {"before": before, "after": after}}

    rows, counter = snapshot()
    require(rows[0][1:3] == (DECIMAL_EDIT_INITIAL, "10.00") and rows[1][1:3] == ("20.00000000", "20.00"),
            "Incorrect SQL Server decimal edit fixture seed")
    for submitted, issue in (
        (draft(rows[0][3], DECIMAL_EDIT_INITIAL[:-1] + "7", DECIMAL_EDIT_APPROVED), "stale"),
        (draft(rows[0][3], "10.00", "10000000.00", "required_amount"), "unsupported"),
        (draft(rows[0][3], "10.00", "12.345", "required_amount"), "unsupported"),
        (draft(rows[0][3], "10.00", "12.3", "required_amount"), "unsupported"),
        (draft(rows[0][3], "10.00", None, "required_amount"), "unsupported"),
        (draft(rows[0][3], "10.00", "１２.３４", "required_amount"), "invalid_request"),
        (draft(rows[0][3], "10.00", "1e1", "required_amount"), "invalid_request"),
        (draft(rows[0][3], "10.00", 12.34, "required_amount"), "invalid_request"),
        ({**draft(rows[0][3], DECIMAL_EDIT_INITIAL, DECIMAL_EDIT_APPROVED),
          "decimal_values": {"before": DECIMAL_EDIT_INITIAL}}, "invalid_request"),
        ({**draft(rows[0][3], DECIMAL_EDIT_INITIAL, DECIMAL_EDIT_APPROVED), "before": "1", "after": "2"}, "invalid_request"),
    ):
        expect_issue(edit("review", submitted, item=relation), issue)
    require(snapshot() == (rows, counter), "Refused SQL Server decimal edits changed committed values or rowversion")

    for column, after in (("amount", DECIMAL_EDIT_APPROVED), ("amount", None), ("amount", "0.00000000"),
                          ("required_amount", "-0.01"), ("required_amount", "10.00")):
        index = 1 if column == "amount" else 2
        before = rows[0][index]
        submitted = draft(rows[0][3], before, after, column)
        reviewed = edit("review", submitted, item=relation).get("native_sqlserver_edit", {})
        statement = (f"UPDATE [fixture].[decimal_editable] SET [{column}]=@value "
                     f"OUTPUT INSERTED.[id],CONVERT(varchar(82),INSERTED.[{column}]),INSERTED.[rv] "
                     "WHERE [id]=@key AND [rv]=@rowversion")
        require(set(reviewed) == {"digest", "statement"} and re.fullmatch("[0-9a-f]{64}", reviewed["digest"])
                and reviewed["statement"] == statement and snapshot() == (rows, counter),
                "SQL Server did not review the bound decimal edit without changing the row")
        approved = {**submitted, "digest": reviewed["digest"]}
        if after == DECIMAL_EDIT_APPROVED:
            tampered = {**approved, "decimal_values": {"before": before, "after": after[:-1] + "2"}}
            expect_issue(edit("apply", tampered, item=relation), "stale")
            require(snapshot() == (rows, counter), "SQL Server applied a decimal different from the approved value")
        applied = edit("apply", approved, item=relation)
        require(applied.get("native_sqlserver_edit") == {"applied": True}, "SQL Server did not confirm the reviewed decimal edit")
        changed, next_counter = snapshot()
        expected = list(rows[0])
        expected[index], expected[3] = after, next_counter
        # The counter takes one or two steps per UPDATE (see advanced_once); the version of the edited row is the counter.
        require(advanced_once(counter, next_counter) and changed == [tuple(expected), rows[1]],
                "SQL Server reviewed decimal edit rounded the value or changed neighboring data: "
                f"{column}={after!r} counter {counter!r} -> {next_counter!r}; got {changed!r}; expected {[tuple(expected), rows[1]]!r}")
        expect_issue(edit("apply", approved, item=relation), "stale")
        require(snapshot() == (changed, next_counter), "Replayed SQL Server decimal edit advanced rowversion")
        rows, counter = changed, next_counter


def batch_edit_snapshot(execute, reader_password, table):
    require(table in {"batch_editable", "desktop_batch_editable"}, "Unexpected SQL Server batch edit fixture")
    extras = BATCH_EDIT_EXTRAS if table == "batch_editable" else ()
    extra_cells = "".join(f", '|', {column}" for column in extras)
    lines = execute(f"""
SELECT CONCAT(id,'|',quantity,'|',COALESCE(CONVERT(varchar(48),CONVERT(varbinary(24),caption),2),'-'),'|',
              COALESCE(CONVERT(varchar(41),amount),'-'),'|',protected_quantity{extra_cells},'|',CONVERT(varchar(16),CONVERT(binary(8),rv),2))
FROM fixture.{table} ORDER BY id;
SELECT CONVERT(varchar(16),@@DBTS,2);
GO
""", "codeyard_reader", reader_password).decode("ascii").splitlines()
    require(len(lines) == 3 and re.fullmatch("[0-9a-fA-F]{16}", lines[2]), "Invalid SQL Server batch edit readback")
    pattern = (r"([12])\|(-?[0-9]+)\|(-|(?:[0-9a-fA-F]{4}){0,12})\|(-|-?[0-9]{1,30}\.[0-9]{8})"
               + r"\|(-?[0-9]+)" * (1 + len(extras)) + r"\|([0-9a-fA-F]{16})")
    rows = []
    for key, line in enumerate(lines[:2], start=1):
        match = re.fullmatch(pattern, line)
        require(match and int(match[1]) == key, "Invalid SQL Server batch edit row witness")
        quantity, caption, amount, *remaining = match.groups()[1:]
        rows.append((key, int(quantity), None if caption == "-" else bytes.fromhex(caption),
                     None if amount == "-" else amount, *map(int, remaining[:-1]), int(remaining[-1], 16)))
    return rows, int(lines[2], 16)


def verify_batch_row_edits(edit, expect_issue, execute, reader_password):
    table = "batch_editable"
    relation = {"schema": "fixture", "name": table, "kind": "table"}

    def snapshot():
        return batch_edit_snapshot(execute, reader_password, table)

    def draft(rowversion, changes):
        return {"environment": "staging", "key_column": "id", "rowversion_column": "rv",
                "key": "1", "rowversion": f"{rowversion:016x}", "changes": changes}

    def integer(column, before, after):
        return {"column": column, "before": str(before), "after": str(after)}

    def formatted(column, kind, before, after):
        return {"column": column, f"{kind}_values": {"before": before, "after": after}}

    original, counter = snapshot()
    first_extras = tuple(range(101, 106))
    second_extras = tuple(range(201, 206))
    require(original[0][1:-1] == (10, TEXT_EDIT_INITIAL.encode("utf-16-le"), DECIMAL_EDIT_INITIAL, 99, *first_extras)
            and original[1][1:-1] == (20, "untouched".encode("utf-16-le"), "20.00000000", 100, *second_extras),
            "Incorrect SQL Server batch edit fixture seed")
    changes = [integer("quantity", 10, 11),
               formatted("caption", "text", TEXT_EDIT_INITIAL, TEXT_EDIT_APPROVED),
               formatted("amount", "decimal", DECIMAL_EDIT_INITIAL, DECIMAL_EDIT_APPROVED)]
    extra_changes = [integer(column, before, before + 10) for column, before in zip(BATCH_EDIT_EXTRAS, first_extras)]
    peer = integer("protected_quantity", 99, 100)
    before = draft(original[0][-1], changes)
    for submitted, issue in (
        (draft(original[0][-1], changes[:1]), "invalid_request"),
        (draft(original[0][-1], changes + extra_changes + [peer]), "invalid_request"),
        (draft(original[0][-1], [changes[0], integer("Quantity", 10, 12)]), "invalid_request"),
        ({**before, **integer("quantity", 10, 11)}, "invalid_request"),
        (draft(original[0][-1], [changes[0], peer]), "requires_review_privileges"),
        (draft(original[1][-1], changes), "stale"),
        (draft(original[0][-1], [changes[0], formatted("caption", "text", TEXT_EDIT_INITIAL.rstrip(" "), TEXT_EDIT_APPROVED)]),
         "stale"),
    ):
        expect_issue(edit("review", submitted, item=relation), issue)
    require(snapshot() == (original, counter), "Refused SQL Server batch edits changed the row or rowversion")

    def apply_batch(changes, rows, counter, expected, *, check_order=False):
        submitted = draft(rows[0][-1], changes)
        assignments = ",".join(f"[{change['column']}]=@value{index}" for index, change in enumerate(changes))
        outputs = []
        for change in changes:
            inserted = f"INSERTED.[{change['column']}]"
            if "text_values" in change:
                inserted = f"CONVERT(varbinary(8000),{inserted})"
            elif "decimal_values" in change:
                inserted = f"CONVERT(varchar(82),{inserted})"
            outputs.append(inserted)
        statement = (f"UPDATE [fixture].[batch_editable] SET {assignments} "
                     f"OUTPUT INSERTED.[id],{','.join(outputs)},INSERTED.[rv] WHERE [id]=@key AND [rv]=@rowversion")
        review = edit("review", submitted, item=relation).get("native_sqlserver_edit", {})
        require(set(review) == {"digest", "statement"} and re.fullmatch("[0-9a-f]{64}", review["digest"])
                and review["statement"] == statement and snapshot() == (rows, counter),
                "SQL Server did not review one bound batch statement without changing the row")
        approved = {**submitted, "digest": review["digest"]}
        if check_order:
            for tampered in (
                [changes[1], changes[0], *changes[2:]],
                [integer("quantity", 10, 12), *changes[1:]],
            ):
                expect_issue(edit("apply", {**approved, "changes": tampered}, item=relation), "stale")
                require(snapshot() == (rows, counter), "SQL Server applied a batch different from the approved changes")
        require(edit("apply", approved, item=relation).get("native_sqlserver_edit") == {"applied": True},
                "SQL Server did not confirm the reviewed batch edit")
        changed, next_counter = snapshot()
        require(advanced_once(counter, next_counter) and changed == [(1, *expected, next_counter), rows[1]],
                "SQL Server did not apply every approved cell and only those cells in one row update")
        expect_issue(edit("apply", approved, item=relation), "stale")
        require(snapshot() == (changed, next_counter), "Replayed SQL Server batch edit advanced rowversion")
        return changed, next_counter

    rows, counter = apply_batch(changes, original, counter,
                                (11, TEXT_EDIT_APPROVED.encode("utf-16-le"), DECIMAL_EDIT_APPROVED, 99, *first_extras),
                                check_order=True)
    rows, counter = apply_batch([formatted("caption", "text", TEXT_EDIT_APPROVED, None),
                                 formatted("amount", "decimal", DECIMAL_EDIT_APPROVED, None)], rows, counter,
                                (11, None, None, 99, *first_extras))
    apply_batch([integer("quantity", 11, 12), formatted("caption", "text", None, ""),
                 formatted("amount", "decimal", None, "0.00000000"), *extra_changes], rows, counter,
                (12, b"", "0.00000000", 99, *(value + 10 for value in first_extras)))


def stage_desktop(app_tests, driver, folder):
    binaries = folder / "binaries"
    binaries.mkdir(mode=0o700)
    executable = shutil.copy2(app_tests, binaries / "codeyard-test")
    companion = shutil.copy2(driver, binaries / "codeyard-database-driver")
    return executable, companion


def run_desktop_test(command, *, selector, description, secrets, timeout, env=None):
    def report(output, errors, *, failed):
        def decode(value):
            return value.decode("utf-8", errors="replace") if isinstance(value, bytes) else value or ""

        output, errors = decode(output), decode(errors)
        require(all(secret not in output and secret not in errors for secret in secrets),
                f"{description} exposed a fixture credential; output withheld")
        print(output, end="")
        if failed:
            print(errors, end="", file=sys.stderr)

    try:
        result = subprocess.run(command, env=env, capture_output=True, text=True, encoding="utf-8",
                                errors="replace", timeout=timeout)
    except subprocess.TimeoutExpired as expired:
        report(expired.stdout, expired.stderr, failed=True)
        raise RuntimeError(f"{description} timed out after {timeout} seconds") from None
    lines = result.stdout.splitlines()
    exact_result = (lines.count("running 1 test") == 1
                    and lines.count(f"test {selector} ... ok") == 1
                    and sum(line.startswith("test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;") for line in lines) == 1)
    passed = result.returncode == 0 and exact_result
    report(result.stdout, result.stderr, failed=not passed)
    require(passed, f"{description} did not execute and pass exactly one test (exit {result.returncode})")


def verify_desktop_mocks(executable):
    cases = (
        "tests::sqlserver::sqlserver_mock_companion_exercises_native_desktop_workflow",
        "tests::sqlserver::sqlserver_mock_companion_exercises_reviewed_cell_desktop_workflow",
        "saved_tls_tests::sqlserver_mock_saved_tls_rotation_verifies_before_saving",
    )
    for case in cases:
        selector = f"workbench::database_glue::postgres::{case}"
        run_desktop_test([executable, selector, "--exact", "--test-threads=1"], selector=selector,
                         description=f"SQL Server mock desktop test {case}", secrets=(), timeout=90)


def verify_desktop(executable, port, folder, password):
    state = folder / "app-state"
    settings = folder / "app-config"
    state.mkdir()
    settings.mkdir()
    environment = {
        **os.environ,
        "CODEYARD_STATE_DIR": str(state),
        "CODEYARD_CONFIG_DIR": str(settings),
        "CODEYARD_TEST_NATIVE_SQLSERVER_PORT": str(port),
        "CODEYARD_TEST_NATIVE_SQLSERVER_PASSWORD": password,
        "CODEYARD_TEST_NATIVE_SQLSERVER_CA": str(folder / "ca.pem"),
    }
    selector = "workbench::database_glue::postgres::tests::sqlserver::sqlserver_desktop_connects_and_browses_read_only"
    run_desktop_test([executable, selector, "--exact", "--ignored", "--test-threads=1"], selector=selector,
                     description="SQL Server live desktop read test", secrets=(password,), timeout=90, env=environment)


def desktop_edit_snapshot(execute, reader_password):
    data = execute("""
SELECT CONCAT(id,'|',quantity,'|',CONVERT(varchar(16),CONVERT(binary(8),rv),2))
FROM fixture.desktop_editable ORDER BY id;
SELECT CONCAT('dbts|',CONVERT(varchar(16),@@DBTS,2)) WHERE DB_NAME()=N'codeyard_fixture';
GO
""", "codeyard_reader", reader_password)
    lines = [line.strip() for line in data.decode("ascii").splitlines() if line.strip()]
    require(len(lines) == 3, "Independent SQL Server reader did not return two rows and the rowversion counter")
    matches = [re.fullmatch(r"([12])\|(-?\d+)\|([0-9A-Fa-f]{16})", line) for line in lines[:2]]
    counter = re.fullmatch(r"dbts\|([0-9A-Fa-f]{16})", lines[2])
    require(all(matches) and counter is not None, "Independent SQL Server reader returned an invalid desktop edit witness")
    rows = [(int(row[1]), int(row[2]), int(row[3], 16)) for row in matches]
    require([row[0] for row in rows] == [1, 2], "Independent SQL Server reader returned unexpected desktop edit keys")
    return rows, int(counter[1], 16)


def verify_desktop_edit(executable, port, folder, reader_password, execute, admin_password, writer_password, *, kind):
    def snapshot():
        if kind == "text":
            return text_edit_snapshot(execute, reader_password, "desktop_text_editable")
        if kind == "decimal":
            return decimal_edit_snapshot(execute, reader_password, "desktop_decimal_editable")
        if kind == "batch":
            return batch_edit_snapshot(execute, reader_password, "desktop_batch_editable")
        return desktop_edit_snapshot(execute, reader_password)

    before, previous_counter = snapshot()
    if kind == "text":
        initial = [(TEXT_EDIT_INITIAL.encode("utf-16-le"), "required".encode("utf-16-le")),
                   ("untouched".encode("utf-16-le"), "neighbor".encode("utf-16-le"))]
        approved = (TEXT_EDIT_APPROVED.encode("utf-16-le"), *initial[0][1:])
    elif kind == "decimal":
        initial = [(DECIMAL_EDIT_INITIAL, "10.00"), ("20.00000000", "20.00")]
        approved = (DECIMAL_EDIT_APPROVED, *initial[0][1:])
    elif kind == "batch":
        initial = [(10, TEXT_EDIT_INITIAL.encode("utf-16-le"), DECIMAL_EDIT_INITIAL, 99),
                   (20, "untouched".encode("utf-16-le"), "20.00000000", 100)]
        approved = (11, TEXT_EDIT_APPROVED.encode("utf-16-le"), DECIMAL_EDIT_APPROVED, 99)
    else:
        initial = [(10,), (20,)]
        approved = (11,)
    require([row[1:-1] for row in before] == initial, f"The SQL Server desktop {kind} edit table is not in its initial state")
    scope = folder / ("desktop-edit" if kind == "integer" else f"desktop-{kind}-edit")
    scope.mkdir(mode=0o700)
    state, config, overlay = (scope / name for name in ("state", "config", "policy-mount"))
    for path in (state, config, overlay):
        path.mkdir(mode=0o700)
    policy = write_policy(scope / "staging-policy.json", port, "staging")
    connection = {"port": port, "password": writer_password, "ca": str(folder / "ca.pem")}
    if kind != "integer":
        connection[kind] = True
    fixture = private_json(scope / "connection.json", connection)
    selector = "workbench::database_glue::postgres::tests::sqlserver::sqlserver_desktop_applies_live_reviewed_cell_edit"
    command = ["/usr/bin/env", f"CODEYARD_STATE_DIR={state}", f"CODEYARD_CONFIG_DIR={config}",
               f"CODEYARD_TEST_SQLSERVER_LIVE_EDIT_FIXTURE={fixture}",
               "/usr/bin/timeout", "--kill-after=5s", "90s", executable, "--exact", selector, "--ignored", "--test-threads=1"]
    try:
        run_desktop_test(policy_command(overlay, policy, command), selector=selector,
                         description=f"SQL Server live desktop {kind} edit test",
                         secrets=(reader_password, admin_password, writer_password), timeout=110)
    finally:
        fixture.unlink()
    after, counter = snapshot()
    expected = (1, *approved, counter)
    require(advanced_once(previous_counter, counter) and after == [expected, before[1]],
            "Independent SQL Server reader did not observe exactly one confirmed desktop update")
    require(not os.path.lexists("/etc/codeyard"), "The host Codeyard policy path must remain absent")


def verify_desktop_tls_rollover(executable, scope, port, password, phase):
    environment = {
        **os.environ,
        "CODEYARD_STATE_DIR": str(scope / "state"),
        "CODEYARD_CONFIG_DIR": str(scope / "config"),
        "CODEYARD_TEST_SQLSERVER_ROLLOVER_SCOPE": str(scope),
        "CODEYARD_TEST_SQLSERVER_ROLLOVER_PHASE": phase,
        "CODEYARD_TEST_SQLSERVER_ROLLOVER_PORT": str(port),
        "CODEYARD_TEST_SQLSERVER_ROLLOVER_PASSWORD": password,
    }
    selector = "workbench::database_glue::postgres::saved_tls_tests::sqlserver_desktop_rotates_saved_tls_after_server_restart"
    run_desktop_test([executable, selector, "--exact", "--ignored", "--test-threads=1"], selector=selector,
                     description=f"SQL Server desktop TLS trust {phase} restart", secrets=(password,), timeout=90, env=environment)


def verify_tls_rollover(driver, container, port, folder, reader_password, execute, *, executable=None):
    old = reader_source(port, folder, reader_password)
    next_ca = (folder / "other-ca.pem").read_text(encoding="ascii")
    new = {**old, "ca_certificate_pem": next_ca}
    overlap = {**old, "ca_certificate_pem": old["ca_certificate_pem"] + "\n" + next_ca}
    system = {key: value for key, value in old.items() if key != "ca_certificate_pem"}

    def verify_trust(source, *, succeeds):
        reply = companion_request(driver, source, "verify-profile", expected=succeeds)
        expected = {"profile_verified": True} if succeeds else {"native_read_issue": {"code": "tls_failed"}}
        require(reply == expected, "Unexpected verified TLS result during SQL Server trust rotation")

    def readback():
        statement = "SELECT CONCAT(DB_NAME(),N'|',id,N'|',label) FROM fixture.events WHERE id=1;\nGO\n"
        return execute(statement, old["user"], reader_password, timeout=8).decode("utf-8").strip()

    verify_trust(old, succeeds=True)
    verify_trust(new, succeeds=False)
    verify_trust(overlap, succeeds=True)
    before = readback()
    require(before == "codeyard_fixture|1|çağrı", "Unexpected original SQL Server rollover fixture row")
    if executable is not None:
        scope = folder / "desktop-tls"
        scope.mkdir(mode=0o700)
        for name in ("state", "config"):
            (scope / name).mkdir(mode=0o700)
        shutil.copyfile(folder / "ca.pem", scope / "original.pem")
        shutil.copyfile(folder / "other-ca.pem", scope / "replacement.pem")
        verify_desktop_tls_rollover(executable, scope, port, reader_password, "before")

    run(["docker", "stop", "--time", "20", container])
    for leaf in ("server.pem", "server.key"):
        os.replace(folder / "next-tls" / leaf, folder / "active-tls" / leaf)
    run(["docker", "start", container])
    require(run(["docker", "port", container, "1433/tcp"]).decode().strip() == f"127.0.0.1:{port}",
            "The SQL Server rollover changed the fixture endpoint")

    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        try:
            after = readback()
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
            time.sleep(1)
            continue
        require(after == before, "Independent SQL Server readback changed after TLS rollover")
        break
    else:
        raise RuntimeError("The disposable SQL Server did not recover after TLS rollover")

    verify_trust(old, succeeds=False)
    verify_trust(system, succeeds=False)
    verify_trust(new, succeeds=True)
    verify_trust(overlap, succeeds=True)
    reply = companion_request(driver, new, "query", sql="SELECT id,label FROM fixture.events WHERE id=1")
    grid = reply.get("grid", {})
    require(grid.get("columns") == ["id", "label"] and grid.get("rows") == [[{"kind": "text", "text": "1"}, {"kind": "text", "text": "çağrı"}]]
            and grid.get("more_rows") is False, "The companion could not read the preserved row with only the new CA")
    if executable is not None:
        verify_desktop_tls_rollover(executable, scope, port, reader_password, "after")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--driver", type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--app-tests", type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--desktop-mocks-only", action="store_true",
                        help="run the three exact app mock tests without requiring Docker or a companion")
    parser.add_argument("--machine-policy-namespace", action="store_true",
                        help="verify reviewed row edits through an isolated policy mount on a disposable GitHub-hosted Linux runner")
    parser.add_argument("--acceptance-receipt", type=Path, metavar="PATH",
                        help="write a new JSON receipt after the full live fixture and cleanup succeed")
    args = parser.parse_args()
    if args.acceptance_receipt is not None:
        if args.desktop_mocks_only or args.driver is None or args.app_tests is None or not args.machine_policy_namespace:
            parser.error("--acceptance-receipt requires the live driver, app tests and machine policy fixture")
        if os.path.lexists(args.acceptance_receipt):
            parser.error("--acceptance-receipt must name a new file")
    if args.desktop_mocks_only:
        if args.app_tests is None or args.driver is not None or args.machine_policy_namespace:
            parser.error("--desktop-mocks-only requires --app-tests without live fixture arguments")
        verify_desktop_mocks(args.app_tests)
        return
    if args.driver is None:
        parser.error("--driver is required for the live fixture")
    if args.machine_policy_namespace:
        require(sys.platform == "linux" and os.getuid() != 0 and os.environ.get("GITHUB_ACTIONS") == "true"
                and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted" and not os.path.lexists("/etc/codeyard"),
                "SQL Server row edit tests require a fresh hosted Linux runner without a machine policy")
    require(not (os.environ.get("DOCKER_HOST") and os.environ.get("DOCKER_CONTEXT")),
            "Select the local Docker daemon with either DOCKER_HOST or DOCKER_CONTEXT")
    endpoint = os.environ.get("DOCKER_HOST") or run(
        ["docker", "context", "inspect", "--format", "{{.Endpoints.docker.Host}}"]).decode().strip()
    require(endpoint.startswith("unix://"), "Use a local Docker daemon for the disposable SQL Server fixture")
    daemon = run(["docker", "info", "--format", "{{.OSType}}/{{.Architecture}}"]).decode().strip()
    require(daemon in {"linux/x86_64", "linux/amd64"}, "The official SQL Server fixture requires Linux x86-64 Docker")
    with tempfile.TemporaryDirectory(prefix="codeyard-sqlserver-", dir="/tmp") as scratch:
        folder = Path(scratch)
        credentials(folder)
        name = "codeyard-sqlserver-" + uuid.uuid4().hex
        admin_password = "Cy!4" + secrets.token_hex(24)
        reader_password = "Reader!4" + secrets.token_hex(24)
        writer_password = "Writer!4" + secrets.token_hex(24) if args.machine_policy_namespace else None
        # Explicit host port survives the fixture stop/start. Docker refuses a
        # busy port at start, before any connection or independent readback.
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
        command = ["docker", "create", "--name", name, "--label", "com.codeyard.fixture=sqlserver",
                   "-e", "ACCEPT_EULA=Y", "-e", "MSSQL_PID=Developer", "-e", "MSSQL_SA_PASSWORD",
                   "-p", f"127.0.0.1:{port}:1433"]
        for path, target in (("mssql.conf", "/var/opt/mssql/mssql.conf"), ("active-tls", "/etc/codeyard-fixture-tls")):
            command += ["--mount", f"type=bind,source={folder / path},target={target},readonly"]
        container = None
        try:
            created = run([*command, IMAGE], timeout=300, env={**os.environ, "MSSQL_SA_PASSWORD": admin_password}).decode().strip()
            require(re.fullmatch("[0-9a-f]{64}", created), "Docker returned an invalid disposable container identity")
            container = created
            run(["docker", "start", container])
            require(run(["docker", "port", container, "1433/tcp"]).decode().strip() == f"127.0.0.1:{port}",
                    "SQL Server fixture port is not the selected loopback endpoint")
            execute, start_holder = setup_database(container, admin_password, reader_password, writer_password)
            edit_fixture = (execute, admin_password, writer_password) if writer_password is not None else None
            executable, companion = stage_desktop(args.app_tests, args.driver, folder) if args.app_tests is not None else (None, args.driver)
            if args.acceptance_receipt is not None:
                driver_sha256 = file_sha256(companion)
                desktop_tests_sha256 = file_sha256(executable)
            select_checks, trigger_drift_refused = verify(str(companion), port, folder, reader_password, edit_fixture=edit_fixture)
            source = reader_source(port, folder, reader_password)
            verify_estimated_plans(str(companion), source, execute, admin_password)
            if executable is not None:
                verify_desktop(executable, port, folder, reader_password)
                if edit_fixture is not None:
                    for kind in ("integer", "text", "decimal", "batch"):
                        verify_desktop_edit(executable, port, folder, reader_password, *edit_fixture, kind=kind)
            verify_blocked_work_cancellation(str(companion), source, execute, start_holder, admin_password)
            verify_tls_rollover(str(companion), container, port, folder, reader_password, execute, executable=executable)
            if args.acceptance_receipt is not None:
                raw_build = execute("SELECT CONVERT(varchar(32),SERVERPROPERTY('ProductVersion'));\nGO\n",
                                    "sa", admin_password).strip()
                require(re.fullmatch(rb"16\.0\.[0-9]+\.[0-9]+", raw_build) is not None,
                        "The disposable fixture did not report a SQL Server 2022 build")
                sql_server_build = raw_build.decode("ascii")
                require(file_sha256(companion) == driver_sha256, "The staged SQL Server companion changed during acceptance")
                require(file_sha256(executable) == desktop_tests_sha256, "The staged desktop test executable changed during acceptance")
        finally:
            if container is None:
                # A timed-out create can have reached the daemon already.
                subprocess.run(["docker", "rm", "-f", name], capture_output=True, timeout=20)
            else:
                run(["docker", "rm", "-f", container], timeout=20)
    if args.acceptance_receipt is not None:
        private_json(args.acceptance_receipt, {
            "version": 2,
            "sql_server_build": sql_server_build,
            "driver_sha256": driver_sha256,
            "desktop_tests_sha256": desktop_tests_sha256,
            "engine_read_cancellation": True,
            "engine_export_cancellation": True,
            "engine_encrypted_cancellation": True,
            "desktop_saved_tls_rollover": True,
            "managed_desktop_edit": True,
            "atomic_same_row_edit": True,
            "trigger_drift_refused": trigger_drift_refused,
            "select_checks": select_checks,
        })
    print("SQL Server TLS, catalog, pagination, bounded export and operation isolation passed.")
    print("SQL Server engine-observed read and export cancellation with fresh readbacks passed.")
    print("SQL Server same-endpoint CA rollover and independently preserved database row passed.")
    if args.app_tests is not None:
        print("SQL Server desktop rejected stale TLS trust, updated the same saved profile, and reconnected after rollover.")
    if args.machine_policy_namespace:
        print("SQL Server managed reviewed row edits, stale witnesses and independent readback passed.")
        if args.app_tests is not None:
            print("SQL Server managed desktop integer, text, decimal and atomic same-row edits passed independent readback.")


if __name__ == "__main__":
    main()
