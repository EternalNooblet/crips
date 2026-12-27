# Storage

Source: [`lib/Storage.crips`](../../../lib/Storage.crips) · [Reference index](../README.md)

Key/value storage with two interfaces: simple list-of-`Entry` helpers plus legacy escaped flat-file loading, and a page-based binary database (`Db`) with transactions, a write-ahead log, and crash recovery. The database stores 512-byte pages in memory, indexes keys with 64 hash buckets, and persists as a single file with a companion `.wal` file. `load` can read either a valid database or the legacy flat format; `save` always writes a database transaction. There is no file locking or concurrency control, no handle kept open between calls, evaluation is synchronous, and failures are reported with `Outcome` unless noted otherwise.

## Exports

`Entry`, `load`, `save`, `lookup`, `put-entry!`, `remove!`, `contains?`, `Db`, `WalOp`, `db-open`, `db-close`, `db-begin`, `db-commit`, `db-rollback`, `db-get`, `db-put!`, `db-delete!`, `db-keys`, `db-count`, `db-recover`

## `Entry`

```crips
(blueprint Entry (key Text) (value Text))
```

Record with `key` and `value` `Text` fields. It is the unit used by the list helpers (`lookup`, `put-entry!`, `remove!`, `contains?`) and by `load` and `save`. Lists of entries are not forced to have unique keys; the helper behavior for duplicates is described below.

## `load`

```crips
(cane load ((path (view Text))) -> (Outcome (List Entry) Problem))
```

Loads entries from `path`. A read failure returns `Err` with `"storage-load"` added as context. When the file is readable, it first tries `db-open`: a valid database is read in full (including any committed WAL replay performed by `db-open`) and returned as an `Entry` list in the database's key-scan order. If `db-open` rejects the file, `load` falls back to the legacy flat format: lines separated by `\n`, ignoring empty lines and lines with fewer than two tab-separated fields; the first two fields are unescaped (`\\`, `\n`, and `\t` are recognized, while an unknown backslash escape drops the backslash and keeps the next character) and become the key and value, and extra fields are ignored. Returns `Ok` with the entries. Because of this fallback, a corrupt or non-database file can be interpreted as flat text rather than producing an error.

## `save`

```crips
(cane save ((path (view Text)) (entries (view (List Entry)))) -> (Outcome () Problem))
```

Replaces all contents of the database at `path` with `entries` in one transaction. It opens an existing valid database, or creates a new empty database when the file is missing; if `db-open` fails for an existing file, returns `Err` with `"storage-save"` context and does not write a flat file. Inside a transaction it deletes every current key, then inserts each entry with `db-put!`, ignoring individual delete and put results, and finally commits and closes. Duplicate keys in `entries` therefore leave the last value, and entries that fail to insert (for example a key/value too large for a page) are silently skipped. Returns the commit `Outcome`: `Ok ()` after the main database is written and the WAL removed, or `Err` from the main write (with `"db-write"` context), after which close rolls back the in-memory transaction.

## `lookup`

```crips
(cane lookup ((entries (view (List Entry))) (key (view Text))) -> (Maybe Text))
```

Linear-searches `entries` from front to back and returns `Some` containing the value of the first entry whose key equals `key`, or `None` when no match exists. Duplicate keys yield the first value. Only views the list and does not mutate it.

## `put-entry!`

```crips
(cane put-entry! ((entries (edit (List Entry))) (key (view Text)) (value (view Text))) -> ())
```

Rebuilds `entries` under `edit`, replacing every existing entry whose key equals `key` with a new `Entry` holding copies of `key` and `value`. If no matching key exists, appends a new entry at the end. Existing duplicate entries for that key are all replaced rather than collapsed. Returns unit and takes linear time.

## `remove!`

```crips
(cane remove! ((entries (edit (List Entry))) (key (view Text))) -> Bool)
```

Removes every entry whose key equals `key`, rebuilding `entries` under `edit`. Returns `true` if at least one entry was removed and `false` otherwise. The list is replaced even when nothing matched, with other entries unchanged; duplicate keys are all removed.

## `contains?`

```crips
(cane contains? ((entries (view (List Entry))) (key (view Text))) -> Bool)
```

Returns `true` when `lookup` finds an entry for `key` and `false` otherwise. Only views the list; duplicate behavior follows `lookup`.

## `Db`

```crips
(blueprint Db (path Text) (pages (List (List Int))) (txn Bool) (backup (List (List Int))) (ops (List WalOp)))
```

Mutable in-memory image of a page-based database file together with transaction state. Fields: `path` is the main database file path, with the write-ahead log stored at `path + ".wal"`; `pages` is the list of 512-byte integer pages (page 0 is the header, page 1 is the index, and remaining pages are data or free-list pages); `txn` is `true` while a transaction is open; `backup` is a deep copy of the pages captured at transaction start for rollback (empty outside a transaction); and `ops` is the pending list of `WalOp` records for the current transaction (empty outside a transaction). Reads take `view`; mutators take `edit`. A `Db` keeps no open file descriptor or lock and is not safe for concurrent use; construct one with `db-open`. The database format uses the magic `CRIPDB1` and a maximum record size limited by the 512-byte page size.

## `WalOp`

```crips
(blueprint WalOp (kind Int) (key Text) (value Text))
```

Record describing one write-ahead-log operation. `kind` is `1` for a put and `2` for a delete (replay treats any value other than `1` as delete); `key` is the affected key and `value` is the new value, empty for deletes. It is stored in `Db.ops` and encoded into the `.wal` file; exported for inspection.

## `db-open`

```crips
(cane db-open ((path (view Text))) -> (Outcome Db Problem))
```

Opens the database at `path` and returns `Ok Db` or an `Err Problem`. If the file can be read, it requires at least 1024 bytes and the `CRIPDB1` magic, then reads the 32-bit page count from header offset 12 and requires it to be at least `2` and to fit within the file; otherwise it returns `Err` with message `"invalid database file"` or `"invalid database page count"`. Extra trailing bytes beyond the declared pages are ignored. It then checks the companion `.wal`: if readable and parseable with a committed flag, its operations are applied to the opened pages (puts via raw put, deletes via raw delete), the main file is rewritten (ignoring write failure), and the WAL is removed; an uncommitted or malformed WAL is removed without applying operations, and WAL read failure is ignored. If reading the main file fails for any reason (missing file or I/O error), it builds a new empty two-page database, attempts to write it to `path` (ignoring write failure), and returns `Ok Db`. WAL removal invokes the shell `rm -f` on the unquoted `.wal` path.

## `db-close`

```crips
(cane db-close ((db (edit Db))) -> ())
```

If a transaction is open, rolls it back with `db-rollback`; otherwise does nothing. Returns unit. It does not close an operating-system handle because none is kept open, and it does not invalidate the record; after a successful commit it is a no-op.

## `db-begin`

```crips
(cane db-begin ((db (edit Db))) -> ())
```

Starts a transaction when none is open: deep-copies `pages` into `backup`, sets `txn` to `true`, clears `ops`, and writes an uncommitted WAL to `path + ".wal"` (ignoring write errors). If a transaction is already open, does nothing—there are no nested transactions. Returns unit and mutates `db`.

## `db-commit`

```crips
(cane db-commit ((db (edit Db))) -> (Outcome () Problem))
```

If no transaction is open, returns `Ok ()` without writing anything. Otherwise writes a committed WAL, writes all in-memory pages to the main file, and on success removes the WAL, clears `txn`, `backup`, and `ops`, and returns `Ok ()`. If the main-file write fails, returns the write error as `Err` (with `"db-write"` context) and leaves the transaction open with `backup`, `ops`, and the committed WAL intact so the caller can retry or roll back. WAL write failures are ignored.

## `db-rollback`

```crips
(cane db-rollback ((db (edit Db))) -> ())
```

If a transaction is open, restores `pages` from a deep copy of `backup`, clears `txn`, `backup`, and `ops`, and removes the WAL. If no transaction is open, does nothing. Returns unit and reports no errors; WAL removal failure is ignored.

## `db-get`

```crips
(cane db-get ((db (view Db)) (key (view Text))) -> (Maybe Text))
```

Looks up `key` in the current in-memory pages, including uncommitted changes, and returns `Some value` or `None`. Key comparison is exact and case-sensitive; the index uses 64 hash buckets with chaining. Does not touch disk or mutate `db`.

## `db-put!`

```crips
(cane db-put! ((db (edit Db)) (key (view Text)) (value (view Text))) -> (Outcome () Problem))
```

Inserts or updates `key` with `value` in the database, copying both texts. If no transaction is open, it implicitly starts one with `db-begin` (snapshotting pages and writing the WAL); then it updates the in-memory pages. On success it appends a put `WalOp` with `kind` `1` to `ops`, rewrites the uncommitted WAL (ignoring write errors), and returns `Ok ()`. On failure (for example when the key/value does not fit within a 512-byte page) it returns `Err` with message `"database put failed"`; the operation is not recorded in `ops`, and in-memory page structures may already have been partially modified, so roll back rather than continue. Changes are not durable in the main file until `db-commit`.

## `db-delete!`

```crips
(cane db-delete! ((db (edit Db)) (key (view Text))) -> Bool)
```

Deletes `key` from the in-memory database, implicitly starting a transaction if none is open. If the key exists and is removed, appends a delete `WalOp` (`kind` `2`, empty value), rewrites the uncommitted WAL, and returns `true`; if the key is absent, returns `false` and records no operation (although an implicit transaction may still have been started). Removing the last entry from a data page frees that page. The main file is not updated until commit.

## `db-keys`

```crips
(cane db-keys ((db (view Db))) -> (List Text))
```

Returns a new list of all keys in the current in-memory pages, including uncommitted changes. It scans data pages in page-number order and entries in page order, skipping free or empty pages; the order is not sorted and can change across page splits. Does not mutate `db`.

## `db-count`

```crips
(cane db-count ((db (view Db))) -> Int)
```

Returns the number of keys currently present by computing the length of the `db-keys` scan; it does not use a stored counter. Includes uncommitted changes and does not mutate `db`.

## `db-recover`

```crips
(cane db-recover ((path (view Text))) -> (Outcome () Problem))
```

Opens `path` with `db-open`, immediately closes the resulting database, and returns `Ok ()` or the `Err` produced by `db-open`. Since `db-open` already replays committed WAL operations, discards uncommitted or malformed WAL files, and creates a new database when the file cannot be read, this is effectively an open/close recovery check; it performs no extra validation and may create the file when the path is missing.
