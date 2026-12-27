# Dns

Source: [`lib/Dns.crips`](../../../lib/Dns.crips) · [Reference index](../README.md)

DNS wire-format parsing, query encoding, record and EDNS helpers, iterative resolution with optional DNSSEC validation, an in-memory cache with optional persistent file storage, and default/root configuration utilities.

Parsing helpers return `Outcome` values with `Err` problems for malformed input; encoding helpers also return `Outcome`. Several formatters, lookups, and predicates use sentinel results instead: empty text for malformed byte buffers, `None` for missing entries, `false` for failed validation, and `()` from cache mutators. Resolver functions are synchronous and block while polling network jobs; they mutate the supplied `DnsCache` and do not synchronize concurrent access to it. Cache file operations use a best-effort shell-based lock but silently ignore most failures.

## Exports

`TYPE-A`, `TYPE-NS`, `TYPE-CNAME`, `TYPE-SOA`, `TYPE-PTR`, `TYPE-MX`, `TYPE-TXT`, `TYPE-AAAA`, `TYPE-SRV`, `TYPE-OPT`, `TYPE-DS`, `TYPE-RRSIG`, `TYPE-NSEC`, `TYPE-DNSKEY`, `TYPE-NSEC3`, `TYPE-CAA`, `CLASS-IN`, `RCODE-NOERROR`, `RCODE-FORMERR`, `RCODE-SERVFAIL`, `RCODE-NXDOMAIN`, `RCODE-NOTIMP`, `RCODE-REFUSED`, `RCODE-BADVERS`, `DnsHeader`, `DnsQuestion`, `DnsRecord`, `DnsMessage`, `DnsName`, `DnsServer`, `DnsConfig`, `DnsCacheEntry`, `DnsCache`, `DnsDnskey`, `DnsDs`, `DnsRrsig`, `DnsNsec`, `DnsNsec3`, `DnsResolution`, `normalize-name`, `names-equal?`, `name-in-zone`, `rcode-name`, `parse-header`, `parse-name`, `parse-message`, `parse-record`, `parse-dnskey-record`, `parse-ds-record`, `parse-rrsig-record`, `parse-nsec-record`, `parse-nsec3-record`, `verify-rrsig-with-key`, `verify-rrset-with-keys`, `encode-query`, `encode-query-flags`, `encode-query-edns`, `encode-query-a`, `encode-query-aaaa`, `format-ipv4`, `format-ipv6`, `record-ipv4`, `record-ipv6`, `record-txt`, `record-srv-priority`, `record-srv-weight`, `record-srv-port`, `message-opt`, `message-rcode`, `opt-udp-size`, `opt-extended-rcode`, `opt-version`, `opt-do?`, `opt-rcode`, `glue-servers`, `default-trust-anchors`, `default-root-hints`, `config-default`, `config-new`, `config-make`, `config-with-port`, `config-with-timeout`, `config-with-query-timeout`, `config-with-retries`, `config-with-depth`, `config-with-cname`, `config-with-edns-udp`, `config-with-do`, `config-with-dnssec`, `config-with-trust-anchor`, `config-with-trust-anchors`, `cache-new`, `cache-lookup`, `cache-put-record!`, `cache-put-negative!`, `cache-clear-expired!`, `cache-entry-count`, `cache-clear!`, `cache-save-file!`, `cache-load-file`, `cache-default-file`, `parse-server-string`, `fast-address`, `resolve-default`, `resolve-default-timeout`, `resolve-default-cancel`, `resolve-type`, `resolve-records`, `resolve-a`, `resolve-aaaa`, `resolve-cached`, `resolve-address`, `resolve-address-timeout`, `resolve-type-report`, `resolve-report`, `resolve-a-report`, `resolve-aaaa-report`

## `TYPE-A`

```crips
(const TYPE-A 1)
```

DNS type code `1` for A records (4-byte IPv4 address RDATA). Used by query encoders and parsed into `DnsRecord.rdata`; `record-ipv4` formats it.

## `TYPE-NS`

```crips
(const TYPE-NS 2)
```

DNS type code `2` for NS records. The parser places the normalized target name in `DnsRecord.target` and keeps the wire RDATA.

## `TYPE-CNAME`

```crips
(const TYPE-CNAME 5)
```

DNS type code `5` for CNAME records. The parser places the normalized alias target in `DnsRecord.target`; resolvers follow CNAME chains when resolving other types.

## `TYPE-SOA`

```crips
(const TYPE-SOA 6)
```

DNS type code `6` for SOA records. The parser decodes `mname`, `rname`, `serial`, `refresh`, `retry`, `expire`, and `minimum` fields.

## `TYPE-PTR`

```crips
(const TYPE-PTR 12)
```

DNS type code `12` for PTR records. The parser places the normalized target name in `DnsRecord.target`.

## `TYPE-MX`

```crips
(const TYPE-MX 15)
```

DNS type code `15` for MX records. The parser decodes `preference` and the normalized exchange name in `DnsRecord.target`.

## `TYPE-TXT`

```crips
(const TYPE-TXT 16)
```

DNS type code `16` for TXT records. The parser decodes each length-prefixed character string into `DnsRecord.strings`; `record-txt` returns a copy of that list.

## `TYPE-AAAA`

```crips
(const TYPE-AAAA 28)
```

DNS type code `28` for AAAA records (16-byte IPv6 address RDATA). Used by query encoders and parsed into `DnsRecord.rdata`; `record-ipv6` formats it.

## `TYPE-SRV`

```crips
(const TYPE-SRV 33)
```

DNS type code `33` for SRV records. The parser decodes `priority`, `weight`, `port`, and the normalized target name in `DnsRecord.target`.

## `TYPE-OPT`

```crips
(const TYPE-OPT 41)
```

DNS type code `41` for EDNS OPT pseudo-records. Its class carries the UDP payload size, and its TTL packs the extended RCODE, version, and DO bit; see `message-opt` and the `opt-*` helpers.

## `TYPE-DS`

```crips
(const TYPE-DS 43)
```

DNS type code `43` for DS records. Parsed by `parse-ds-record` into key tag, algorithm, digest type, and digest bytes.

## `TYPE-RRSIG`

```crips
(const TYPE-RRSIG 46)
```

DNS type code `46` for RRSIG records. Parsed by `parse-rrsig-record` and verified with `verify-rrsig-with-key` or `verify-rrset-with-keys`.

## `TYPE-NSEC`

```crips
(const TYPE-NSEC 47)
```

DNS type code `47` for NSEC records. Parsed by `parse-nsec-record` into the next name and type bitmap.

## `TYPE-DNSKEY`

```crips
(const TYPE-DNSKEY 48)
```

DNS type code `48` for DNSKEY records. Parsed by `parse-dnskey-record` into flags, protocol, algorithm, public-key bytes, key tag, and RDATA.

## `TYPE-NSEC3`

```crips
(const TYPE-NSEC3 50)
```

DNS type code `50` for NSEC3 records. Parsed by `parse-nsec3-record`; the parser accepts hash algorithm `1` only.

## `TYPE-CAA`

```crips
(const TYPE-CAA 257)
```

DNS type code `257` for CAA records. CAA RDATA is preserved in `DnsRecord.rdata` as raw bytes; no dedicated CAA decoder or helper is provided.

## `CLASS-IN`

```crips
(const CLASS-IN 1)
```

DNS class code `1` (Internet). Query encoders always emit this class, and record filtering in the resolver only accepts class `CLASS-IN`.

## `RCODE-NOERROR`

```crips
(const RCODE-NOERROR 0)
```

Header/EDNS RCODE `0`: no error.

## `RCODE-FORMERR`

```crips
(const RCODE-FORMERR 1)
```

RCODE `1`: format error. When EDNS was used, a non-truncated FORMERR response causes the resolver to retry the query without EDNS.

## `RCODE-SERVFAIL`

```crips
(const RCODE-SERVFAIL 2)
```

RCODE `2`: server failure. Exposed by resolution as an error named `servfail`.

## `RCODE-NXDOMAIN`

```crips
(const RCODE-NXDOMAIN 3)
```

RCODE `3`: nonexistent domain. Resolvers return `Err "nxdomain"`, record a negative cache entry when a usable SOA TTL is present, and expose rcode `3` in resolution reports.

## `RCODE-NOTIMP`

```crips
(const RCODE-NOTIMP 4)
```

RCODE `4`: not implemented. Like FORMERR, triggers a plain-query retry when EDNS was used and the response was not truncated.

## `RCODE-REFUSED`

```crips
(const RCODE-REFUSED 5)
```

RCODE `5`: query refused. Exposed by resolution as an error named `refused`.

## `RCODE-BADVERS`

```crips
(const RCODE-BADVERS 16)
```

RCODE `16`: bad EDNS version. Triggers a plain-query retry when EDNS was used and the response was not truncated.

## `DnsHeader`

```crips
(blueprint DnsHeader (id Int) (flags Int) (qdcount Int) (ancount Int) (nscount Int) (arcount Int) (qr Bool) (aa Bool) (tc Bool) (rd Bool) (ra Bool) (rcode Int))
```

Parsed 12-byte DNS header. Fields: `id` is the 16-bit transaction ID; `flags` is the raw 16-bit flags word; `qdcount`, `ancount`, `nscount`, and `arcount` are the section counts; `qr` marks a response; `aa` marks an authoritative answer; `tc` marks truncation; `rd` is recursion desired; `ra` is recursion available; `rcode` is the low 4-bit header RCODE (combine with `message-rcode` for EDNS extended rcodes).

## `DnsQuestion`

```crips
(blueprint DnsQuestion (name Text) (qtype Int) (qclass Int))
```

A parsed or constructed question. Fields: `name` is the lowercased normalized textual name (root is `"."`), `qtype` is the integer type code, and `qclass` is the integer class code.

## `DnsRecord`

```crips
(blueprint DnsRecord (name Text) (rtype Int) (rclass Int) (ttl Int) (rdata (List Int)) (target Text) (mname Text) (rname Text) (serial Int) (refresh Int) (retry Int) (expire Int) (minimum Int) (preference Int) (strings (List Text)) (priority Int) (weight Int) (port Int))
```

A decoded resource record. Fields: `name` is the normalized lowercased owner name; `rtype`, `rclass`, and `ttl` are the type, class, and TTL seconds; `rdata` is the raw RDATA byte list (the parser rewrites embedded names in NSEC and RRSIG RDATA in uncompressed form). Semantic fields are populated according to type: `target` for NS, CNAME, PTR, MX, and SRV; `mname`, `rname`, `serial`, `refresh`, `retry`, `expire`, `minimum` for SOA; `preference` for MX; `strings` for TXT; and `priority`, `weight`, `port` for SRV. Unused fields remain zero/empty for other types.

## `DnsMessage`

```crips
(blueprint DnsMessage (header DnsHeader) (questions (List DnsQuestion)) (answers (List DnsRecord)) (authorities (List DnsRecord)) (additionals (List DnsRecord)))
```

A complete DNS message. Fields: `header` is a `DnsHeader`; `questions`, `answers`, `authorities`, and `additionals` are lists of `DnsQuestion` and `DnsRecord` parsed from the corresponding sections.

## `DnsName`

```crips
(blueprint DnsName (name Text) (next Int))
```

Result of decoding a wire-format name. Fields: `name` is the lowercased dotted textual name (`"."` for the root), and `next` is the byte offset immediately after the name at its original starting position (after the first pointer or terminating zero byte).

## `DnsServer`

```crips
(blueprint DnsServer (host Text) (port Int))
```

A name-server endpoint. Fields: `host` is a hostname, IPv4 literal, or IPv6 literal (an IPv6 zone suffix may be retained in text and is stripped by the resolver before socket operations), and `port` is the integer UDP/TCP port.

## `DnsConfig`

```crips
(blueprint DnsConfig (roots (List Text)) (default-port Int) (timeout-ms Int) (query-timeout-ms Int) (retries Int) (max-depth Int) (max-cname Int) (edns-udp-size Int) (edns-do Bool) (dnssec Bool) (trust-anchors (List Text)))
```

Resolver configuration. Fields: `roots` is a list of textual root/server endpoints or hints; `default-port` is used when an endpoint has no port; `timeout-ms` is the total resolution deadline; `query-timeout-ms` is the per-attempt query timeout; `retries` is the number of retry passes; `max-depth` limits delegation recursion depth; `max-cname` limits CNAME chasing; `edns-udp-size` is `0` to disable EDNS or a UDP payload size clamped to 512–65535 by config constructors; `edns-do` sets the EDNS DO bit; `dnssec` enables validation and forces DO on when enabled; `trust-anchors` stores textual DS or DNSKEY anchor lines. Config builders copy list fields and clamp numeric fields rather than mutating inputs.

## `DnsCacheEntry`

```crips
(blueprint DnsCacheEntry (name Text) (rtype Int) (negative Bool) (rcode Int) (records (List DnsRecord)) (expires-at Int) (validation Text))
```

One cache entry. Fields: `name` is the normalized lowercased key name; `rtype` is the queried type; `negative` marks a negative entry; `rcode` stores the negative response code; `records` holds copied positive records; `expires-at` is an absolute deadline in monotonic milliseconds; `validation` is a text status such as `"secure"` or `"insecure"`. Per-entry duplicate key suppression is maintained by the cache mutators.

## `DnsCache`

```crips
(blueprint DnsCache (entries (List DnsCacheEntry)))
```

Mutable resolver cache. The single field `entries` is the list of `DnsCacheEntry` values. Mutating functions require `edit` access; lookups use `view`. The cache is not internally synchronized for concurrent use, and expired entries remain until removed by cleanup or a cache mutator.

## `DnsDnskey`

```crips
(blueprint DnsDnskey (flags Int) (protocol Int) (algorithm Int) (public-key (List Int)) (key-tag Int) (rdata (List Int)))
```

Decoded DNSKEY record. Fields: `flags`, `protocol`, and `algorithm` are the header values; `public-key` is the bytes following the 4-byte key header; `key-tag` is the 16-bit RFC-style key tag computed over the full RDATA; `rdata` is a copy of the complete RDATA bytes.

## `DnsDs`

```crips
(blueprint DnsDs (owner Text) (key-tag Int) (algorithm Int) (digest-type Int) (digest (List Int)))
```

Decoded DS trust-anchor/delegation record. Fields: `owner` is the normalized lowercased owner name; `key-tag`, `algorithm`, and `digest-type` are integer fields; `digest` is the raw digest byte list.

## `DnsRrsig`

```crips
(blueprint DnsRrsig (type-covered Int) (algorithm Int) (labels Int) (original-ttl Int) (expiration Int) (inception Int) (key-tag Int) (signer Text) (signature (List Int)))
```

Decoded RRSIG record. Fields: `type-covered` is the covered RR type; `algorithm` and `labels` are integers; `original-ttl` is the original TTL; `expiration` and `inception` are Unix timestamps in seconds; `key-tag` identifies the signing key; `signer` is the normalized lowercased signer name; `signature` is the signature byte list.

## `DnsNsec`

```crips
(blueprint DnsNsec (next-name Text) (types (List Int)))
```

Decoded NSEC record. Fields: `next-name` is the normalized next owner name, and `types` is the list of type codes present in the type bitmap.

## `DnsNsec3`

```crips
(blueprint DnsNsec3 (owner Text) (hash-algorithm Int) (flags Int) (iterations Int) (salt (List Int)) (next-hash (List Int)) (types (List Int)))
```

Decoded NSEC3 record. Fields: `owner` is the normalized lowercased owner name; `hash-algorithm` is the hash algorithm (`1` is supported); `flags` holds the NSEC3 flags; `iterations` is the iteration count; `salt` and the 20-byte `next-hash` are byte lists; `types` is the decoded type bitmap.

## `DnsResolution`

```crips
(blueprint DnsResolution (records (List DnsRecord)) (validation Text) (rcode Int) (error Text))
```

Structured resolution report returned by `resolve-type-report` and its wrappers. Fields: `records` are the resolved records (empty on failure); `validation` is `"secure"`, `"insecure"`, or `"bogus"`; `rcode` is `RCODE-NXDOMAIN` for an NXDOMAIN failure and `0` otherwise; `error` is empty on success or contains the error message (with a `"dnssec bogus: ..."` prefix when a DNSSEC validation detail exists).

## `normalize-name`

```crips
(cane normalize-name ((name (view Text))) -> Text)
```

Trims surrounding whitespace, removes all trailing dots, lowercases ASCII `A`–`Z`, and returns `"."` for an empty result. It performs no label validation and never fails.

## `names-equal?`

```crips
(cane names-equal? ((a (view Text)) (b (view Text))) -> Bool)
```

Compares two names after `normalize-name`, so comparison is case-insensitive and ignores surrounding whitespace and trailing dots. Returns a `Bool`.

## `name-in-zone`

```crips
(cane name-in-zone ((name (view Text)) (zone (view Text))) -> Bool)
```

Returns `true` if the normalized name equals the normalized zone or is a proper subdomain of it (ends with `"."` plus the zone). The root zone `"."` contains every name.

## `rcode-name`

```crips
(cane rcode-name ((rcode Int)) -> Text)
```

Maps known RCODE constants to lowercase text: `"noerror"`, `"formerr"`, `"servfail"`, `"nxdomain"`, `"notimp"`, `"refused"`, or `"badvers"`. Any other integer returns `"rcode-"` plus its decimal value. Never fails.

## `parse-header`

```crips
(cane parse-header ((bs (view (List Int)))) -> (Outcome DnsHeader Problem))
```

Parses the first 12 bytes of a DNS message as a big-endian header. Requires at least 12 bytes; shorter input returns `Err` with `"truncated dns header"`. Extra bytes are ignored. Decodes all header flags and the low 4-bit `rcode`; does not validate counts.

## `parse-name`

```crips
(cane parse-name ((msg (view (List Int))) (start Int)) -> (Outcome DnsName Problem))
```

Decodes a wire-format name starting at `start` inside the full message buffer, following compression pointers and returning the lowercased dotted name plus `next`. Returns `Err` on out-of-range/truncated names, truncated labels or pointers, pointer loops, pointers out of range, more than 64 compression-pointer jumps, names exceeding 255 wire bytes, or invalid label-type bits. The input buffer is not modified.

## `parse-message`

```crips
(cane parse-message ((bs (view (List Int)))) -> (Outcome DnsMessage Problem))
```

Parses a complete DNS message: 12-byte header, `qdcount` questions (name plus 4-byte type/class), then answer, authority, and additional record sections according to the header counts. Returns `Err` on malformed/truncated headers, names, questions, records, or RDATA; bytes after the declared sections are ignored. Names are lowercased; semantic record fields are filled by type as described for `DnsRecord`.

## `parse-record`

```crips
(cane parse-record ((msg (view (List Int))) (off Int)) -> (Outcome DnsParsedRecord Problem))
```

Parses one resource record at offset `off` within the full message buffer and returns a wrapper with `record` and `next` fields inside an `Outcome`. Returns `Err` on malformed names, truncated records/RDATA, or malformed type-specific RDATA. Validates fixed lengths for A and AAAA, decodes names for NS/CNAME/PTR/SOA/MX/SRV, length-prefixed strings for TXT, and rewrites NSEC/RRSIG RDATA with uncompressed names. Unknown types retain raw RDATA with zero/empty semantic fields.

## `parse-dnskey-record`

```crips
(cane parse-dnskey-record ((r (view DnsRecord))) -> (Outcome DnsDnskey Problem))
```

Decodes `record.rdata` as DNSKEY: requires at least 4 bytes (else `Err "malformed DNSKEY record"`), reads flags, protocol, algorithm, the remaining public-key bytes, computes the 16-bit key tag over the full RDATA, and returns a `DnsDnskey` with copied byte lists. Performs no protocol/algorithm or cryptographic validation.

## `parse-ds-record`

```crips
(cane parse-ds-record ((r (view DnsRecord))) -> (Outcome DnsDs Problem))
```

Decodes `record.rdata` as DS: requires at least 4 bytes (else `Err "malformed DS record"`), reads key tag, algorithm, digest type, and the remaining digest bytes, and sets `owner` to the normalized record owner name. Does not validate digest length or digest type.

## `parse-rrsig-record`

```crips
(cane parse-rrsig-record ((r (view DnsRecord))) -> (Outcome DnsRrsig Problem))
```

Decodes `record.rdata` as RRSIG: requires at least 19 bytes and a valid uncompressed signer name at offset 18 followed by at least one signature byte. Returns `Err` with `"malformed RRSIG record"` or the wire-name error on failure. Fields are decoded in network byte order and the signer name is lowercased; time validity and signatures are not checked here.

## `parse-nsec-record`

```crips
(cane parse-nsec-record ((r (view DnsRecord))) -> (Outcome DnsNsec Problem))
```

Decodes `record.rdata` as an uncompressed next name followed by a type bitmap. Returns `Err` for malformed/uncompressed-invalid wire names or malformed bitmap windows (zero/oversized window length or truncated data). Returns the normalized `next-name` and list of type codes.

## `parse-nsec3-record`

```crips
(cane parse-nsec3-record ((r (view DnsRecord))) -> (Outcome DnsNsec3 Problem))
```

Decodes `record.rdata` as NSEC3: requires at least 6 bytes, hash algorithm `1` only (else `Err "unsupported NSEC3 hash algorithm"`), a salt up to its length byte, a 20-byte next hash, and a valid trailing type bitmap. Sets `owner` to the normalized record owner name. Returns `Err` for truncated or malformed fields; does not verify iterated hashes.

## `verify-rrsig-with-key`

```crips
(cane verify-rrsig-with-key ((records (view (List DnsRecord))) (sig (view DnsRrsig)) (key (view DnsDnskey))) -> Bool)
```

Verifies an RRSIG over the supplied RRset records using one `DnsDnskey`, returning `Bool` and never panicking. Returns `false` unless the key protocol is `3`, the key's ZONE flag (`0x0100`) is set, key algorithm and key tag match the signature, and current Unix time is within the inclusive `[inception, expiration]` window. Builds canonical signed data with wildcard owner adjustment from `sig.labels`, canonical RDATA for NS/CNAME/PTR/MX/SOA/SRV or raw RDATA otherwise, sorted encoded RRset entries, and the RRSIG prefix. Supports algorithm `5`/`7` (RSA/SHA-1), `8` (RSA/SHA-256), `10` (RSA/SHA-512), `13` (ECDSA P-256/SHA-256), `14` (ECDSA P-384/SHA-384), and `15` (Ed25519); unsupported algorithms, malformed keys/signatures, or failed cryptographic checks return `false`. It performs no trust-chain or revocation checks.

## `verify-rrset-with-keys`

```crips
(cane verify-rrset-with-keys ((records (view (List DnsRecord))) (rrsigs (view (List DnsRecord))) (keys (view (List DnsDnskey))) (zone (view Text))) -> Bool)
```

Returns `true` if the non-empty RRset records are covered by at least one RRSIG record in `rrsigs` whose covered type equals the first record's `rtype`, whose signer equals `zone` under `names-equal?`, and that verifies with any key in `keys`. Non-RRSIG records and malformed RRSIGs are skipped; returns `false` if none verify. The caller is expected to pass records belonging to the same RRset.

## `encode-query`

```crips
(cane encode-query ((id Int) (name (view Text)) (qtype Int)) -> (Outcome (List Int) Problem))
```

Encodes a standard recursive-query-format DNS message with the supplied `id`, `name`, and `qtype`, using flags `0`, class `CLASS-IN`, one question, and zero answer/authority/additional counts. `id` and `qtype` are masked to 16 bits. Returns `Err "empty dns name"`, `"empty dns label"`, `"dns label too long"` (over 63 bytes), or `"dns name too long"` (over 255 wire bytes) for invalid names. Names are normalized to lowercase without trailing dots.

## `encode-query-flags`

```crips
(cane encode-query-flags ((id Int) (name (view Text)) (qtype Int) (flags Int)) -> (Outcome (List Int) Problem))
```

Same query encoding as `encode-query` but inserts the supplied 16-bit `flags` word (masked with `0xffff`); no flags are set automatically. Uses the same normalization and error behavior for names.

## `encode-query-edns`

```crips
(cane encode-query-edns ((id Int) (name (view Text)) (qtype Int) (flags Int) (udp-size Int) (do-bit Bool)) -> (Outcome (List Int) Problem))
```

Encodes a query with an EDNS OPT pseudo-record when `udp-size > 0`: sets `arcount` to `1` and appends a root-owned OPT record whose class is `udp-size` masked to 16 bits, whose TTL is `0x00008000` when `do-bit` is `true` (otherwise `0`), and whose RDATA is empty. When `udp-size <= 0`, it falls back to `encode-query-flags` with no OPT record. Does not clamp `udp-size`; query-name errors propagate as `Err`.

## `encode-query-a`

```crips
(cane encode-query-a ((id Int) (name (view Text))) -> (Outcome (List Int) Problem))
```

Convenience encoder for an A query (`TYPE-A`), equivalent to `encode-query` with that type; name validation errors propagate as `Err`.

## `encode-query-aaaa`

```crips
(cane encode-query-aaaa ((id Int) (name (view Text))) -> (Outcome (List Int) Problem))
```

Convenience encoder for an AAAA query (`TYPE-AAAA`), equivalent to `encode-query` with that type; name validation errors propagate as `Err`.

## `format-ipv4`

```crips
(cane format-ipv4 ((bs (view (List Int)))) -> Text)
```

Formats a byte list as dotted decimal only when its length is exactly 4; any other length returns `""`. It prints the four values directly without additional range validation or failure.

## `format-ipv6`

```crips
(cane format-ipv6 ((bs (view (List Int)))) -> Text)
```

Formats a byte list only when its length is exactly 16 (otherwise returns `""`). Converts to eight 16-bit groups, prints lowercase hexadecimal without leading zeros, and compresses the longest run of at least two zero groups with `"::"` (the first such longest run on ties). Returns `"::"` for all-zero input.

## `record-ipv4`

```crips
(cane record-ipv4 ((r (view DnsRecord))) -> Text)
```

Returns `format-ipv4` applied to `record.rdata`; returns `""` if the RDATA is not 4 bytes. Does not inspect `rtype`.

## `record-ipv6`

```crips
(cane record-ipv6 ((r (view DnsRecord))) -> Text)
```

Returns `format-ipv6` applied to `record.rdata`; returns `""` if the RDATA is not 16 bytes. Does not inspect `rtype`.

## `record-txt`

```crips
(cane record-txt ((r (view DnsRecord))) -> (List Text))
```

Returns a newly copied list of `record.strings` (the record's TXT character strings). Returns an empty list when no strings were decoded; the input record is not modified.

## `record-srv-priority`

```crips
(cane record-srv-priority ((r (view DnsRecord))) -> Int)
```

Returns the integer `priority` field of a `DnsRecord` without validation; returns `0` for records where it was not populated.

## `record-srv-weight`

```crips
(cane record-srv-weight ((r (view DnsRecord))) -> Int)
```

Returns the integer `weight` field of a `DnsRecord` without validation; returns `0` for records where it was not populated.

## `record-srv-port`

```crips
(cane record-srv-port ((r (view DnsRecord))) -> Int)
```

Returns the integer `port` field of a `DnsRecord` without validation; returns `0` for records where it was not populated.

## `message-opt`

```crips
(cane message-opt ((msg (view DnsMessage))) -> (Maybe DnsRecord))
```

Scans `message.additionals` for the first record whose `rtype` is `TYPE-OPT` and returns `Some` containing that record, or `None`. It does not inspect the message's answers or validate OPT field contents.

## `message-rcode`

```crips
(cane message-rcode ((msg (view DnsMessage))) -> Int)
```

Returns the message's combined RCODE: `header.rcode` ORed with the OPT extended RCODE shifted left by 4 (`opt-rcode`) from the first OPT record in `additionals`, if present. Returns just `header.rcode` when no OPT record exists.

## `opt-udp-size`

```crips
(cane opt-udp-size ((r (view DnsRecord))) -> Int)
```

Returns the OPT record's `rclass` field, which carries the advertised UDP payload size. Does not check that the record is actually an OPT record.

## `opt-extended-rcode`

```crips
(cane opt-extended-rcode ((r (view DnsRecord))) -> Int)
```

Returns the upper 8 bits of the OPT record's `ttl` field (bits 24–31), without shifting into the full RCODE position. Does not validate record type.

## `opt-version`

```crips
(cane opt-version ((r (view DnsRecord))) -> Int)
```

Returns bits 16–23 of the OPT record's `ttl` field, the EDNS version. Does not validate record type.

## `opt-do?`

```crips
(cane opt-do? ((r (view DnsRecord))) -> Bool)
```

Returns `true` when bit `0x8000` of the OPT record's `ttl` field (the DNSSEC OK flag) is set; otherwise `false`. Does not validate record type.

## `opt-rcode`

```crips
(cane opt-rcode ((r (view DnsRecord))) -> Int)
```

Returns `opt-extended-rcode` shifted left by 4, the extended-RCODE contribution to the full 12-bit response code. Does not include the header's low 4-bit RCODE.

## `glue-servers`

```crips
(cane glue-servers ((msg (view DnsMessage)) (zone (view Text)) (ns-names (view (List Text))) (default-port Int)) -> (List DnsServer))
```

Extracts glue address records from `message.additionals` for names in `ns-names` within `zone`, returning deduplicated `DnsServer` values with the supplied `default-port`. Considers only class `CLASS-IN` A (4-byte RDATA) and AAAA (16-byte) records whose normalized owner appears exactly in `ns-names` and satisfies `name-in-zone`; formats addresses with `format-ipv4`/`format-ipv6`. Preserves first-seen order and skips malformed or unrelated records. No network resolution is performed.

## `default-trust-anchors`

```crips
(cane default-trust-anchors () -> (List Text))
```

Returns a new one-element list containing the textual root DS trust anchor for the `.` zone: `". IN DS 20326 8 2 E06D44B80B8F1D39A95C0B0D7C65D08458E880409BBC683457104237C7F8EC8D"`. Used as the validation fallback when configured trust anchors cannot be parsed.

## `default-root-hints`

```crips
(cane default-root-hints () -> (List Text))
```

Returns a new list of 26 literal root-server address strings: 13 IPv4 addresses followed by 13 IPv6 addresses. The list contains no ports, so the configured default port applies when used as roots.

## `config-default`

```crips
(cane config-default () -> DnsConfig)
```

Builds a `DnsConfig` from environment variables and root hints. Reads `CRIPS_DNS_ROOTS`, then `CRIPS_DNS_ROOT_HINTS`, then `CRIPS_DNS_ROOT` as comma-separated server lists (falling back to `default-root-hints`); `CRIPS_DNS_PORT` (default `53`); `CRIPS_DNS_TIMEOUT_MS` (default `5000`); `CRIPS_DNS_QUERY_TIMEOUT_MS` (default `min(1000, timeout)`); `CRIPS_DNS_RETRIES` (`2`); `CRIPS_DNS_MAX_DEPTH` (`16`); `CRIPS_DNS_MAX_CNAME` (`8`); and `CRIPS_DNS_EDNS_UDP` (`1232`). Invalid integers use defaults. `CRIPS_DNS_DNSSEC` enables validation using exact trimmed values `1`, `true`, `yes`, `on`, or `TRUE`; `CRIPS_DNS_DO` independently enables the DO bit, and enabling DNSSEC also forces DO. Trust-anchor lines are accumulated from `CRIPS_DNS_TRUST_ANCHOR`, `CRIPS_DNS_TRUST_ANCHORS`, and an optional readable `CRIPS_DNS_TRUST_ANCHOR_FILE`, ignoring blank lines and lines starting with `;` or `#`; anchors are stored verbatim and parsed during validation. All fields are clamped/copied as described for `DnsConfig`. Reads environment and possibly a file; no network access.

## `config-new`

```crips
(cane config-new ((roots (view (List Text))) (default-port Int) (timeout-ms Int) (retries Int) (max-depth Int)) -> DnsConfig)
```

Constructs a default DNSSEC-off config from roots, default port, timeout, retries, and max depth. Sets query timeout to `min(1000, timeout-ms)`, max CNAME depth to `8`, EDNS UDP size to `1232`, EDNS DO off, and empty trust anchors, then applies the standard config clamping and list copying.

## `config-make`

```crips
(cane config-make ((roots (view (List Text))) (default-port Int) (timeout-ms Int) (query-timeout-ms Int) (retries Int) (max-depth Int) (max-cname Int)) -> DnsConfig)
```

Constructs a config with explicit roots, default port, timeout, query timeout, retries, max depth, and max CNAME depth. Uses EDNS UDP size `1232`, EDNS DO off, DNSSEC off, and empty trust anchors, then applies standard clamping (`timeout-ms >= 1`, `query-timeout-ms >= 1` and capped at `timeout-ms`, `retries >= 0`, `max-depth >= 1`, `max-cname >= 0`, and EDNS size either `0` or `512..65535`) and copies the roots list.

## `config-with-port`

```crips
(cane config-with-port ((cfg (view DnsConfig)) (port Int)) -> DnsConfig)
```

Returns a new config with `default-port` replaced and all fields re-clamped/copied through the standard config constructor. The input config is unchanged.

## `config-with-timeout`

```crips
(cane config-with-timeout ((cfg (view DnsConfig)) (timeout-ms Int)) -> DnsConfig)
```

Returns a new config with the total timeout replaced and query timeout capped at `min(existing query timeout, new timeout)`, then re-clamped by the standard constructor. Input is unchanged.

## `config-with-query-timeout`

```crips
(cane config-with-query-timeout ((cfg (view DnsConfig)) (timeout-ms Int)) -> DnsConfig)
```

Returns a new config with the per-attempt query timeout replaced, then clamped to at least `1` and at most the config's total timeout. Input is unchanged.

## `config-with-retries`

```crips
(cane config-with-retries ((cfg (view DnsConfig)) (retries Int)) -> DnsConfig)
```

Returns a new config with `retries` clamped to at least `0`. Input is unchanged.

## `config-with-depth`

```crips
(cane config-with-depth ((cfg (view DnsConfig)) (depth Int)) -> DnsConfig)
```

Returns a new config with `max-depth` clamped to at least `1`. Input is unchanged.

## `config-with-cname`

```crips
(cane config-with-cname ((cfg (view DnsConfig)) (max-cname Int)) -> DnsConfig)
```

Returns a new config with `max-cname` clamped to at least `0`. Input is unchanged.

## `config-with-edns-udp`

```crips
(cane config-with-edns-udp ((cfg (view DnsConfig)) (udp-size Int)) -> DnsConfig)
```

Returns a new config with `edns-udp-size` set: values `<= 0` disable EDNS by setting `0`, and positive values are clamped to `512..65535`. Input is unchanged.

## `config-with-do`

```crips
(cane config-with-do ((cfg (view DnsConfig)) (enabled Bool)) -> DnsConfig)
```

Returns a new config with `edns-do` set to the supplied boolean. It does not change `dnssec`. Input is unchanged.

## `config-with-dnssec`

```crips
(cane config-with-dnssec ((cfg (view DnsConfig)) (enabled Bool)) -> DnsConfig)
```

Returns a new config with `dnssec` set to the supplied boolean. Enabling it also forces `edns-do` to `true`; disabling it preserves the existing `edns-do` value. Input is unchanged.

## `config-with-trust-anchor`

```crips
(cane config-with-trust-anchor ((cfg (view DnsConfig)) (anchor (view Text))) -> DnsConfig)
```

Returns a new config whose trust-anchor list is a copy of the existing list with one trimmed, non-empty anchor line appended. Empty or whitespace-only input is ignored. The anchor text is not parsed or validated here.

## `config-with-trust-anchors`

```crips
(cane config-with-trust-anchors ((cfg (view DnsConfig)) (anchors (view (List Text)))) -> DnsConfig)
```

Returns a new config whose trust-anchor list is replaced by a copy of the supplied list. The lines are stored verbatim without parsing or validation; an empty list removes configured anchors (validation then falls back to `default-trust-anchors`).

## `cache-new`

```crips
(cane cache-new () -> DnsCache)
```

Creates an empty `DnsCache` with an empty `entries` list. No files are read or written.

## `cache-lookup`

```crips
(cane cache-lookup ((cache (view DnsCache)) (name (view Text)) (rtype Int) (now Int)) -> (Maybe DnsCacheEntry))
```

Looks up normalized `name` and `rtype` in a cache at monotonic timestamp `now`. Scans entries for an exact normalized-name/type match with `expires-at > now`; expired matches are treated as misses and nothing is removed. Returns `Some` with a copy: negative entries retain `negative`, `rcode`, empty records, expiry, and validation; positive entries return copied records with each TTL clamped to `max(0, min(record ttl, remaining-seconds))`, `rcode` set to `0`, and the entry validation. Returns `None` if no live entry matches.

## `cache-put-record!`

```crips
(cane cache-put-record! ((cache (edit DnsCache)) (rec (view DnsRecord)) (now Int)) -> ())
```

Adds a positive record to `cache` using monotonic timestamp `now` and validation `"insecure"`. The record TTL is capped at 86400 seconds; TTL `<= 0` is a no-op. Drops expired entries. For an unexpired matching name/type positive entry, replaces it with a merged entry containing its copied records plus a copied new record, expiry `min(old expiry, new expiry)`, and validation `"insecure"`; if the match is an unexpired negative entry, it removes that entry and this call adds no positive entry. Otherwise appends a new positive entry expiring at `now + ttl*1000`. Mutates the cache in place.

## `cache-put-negative!`

```crips
(cane cache-put-negative! ((cache (edit DnsCache)) (name (view Text)) (rtype Int) (rcode Int) (ttl Int) (now Int)) -> ())
```

Stores a negative cache entry for normalized `name` and `rtype` with `rcode` and TTL capped at 86400 seconds, using monotonic `now` and validation `"insecure"`; TTL `<= 0` is a no-op. Drops all expired entries and any existing entry matching the normalized name and type, then appends a new negative entry with empty records and expiry `now + ttl*1000`. Mutates the cache in place.

## `cache-clear-expired!`

```crips
(cane cache-clear-expired! ((cache (edit DnsCache)) (now Int)) -> ())
```

Removes all entries whose `expires-at <= now` (monotonic milliseconds), cloning the remaining entries and preserving order. Mutates the cache in place.

## `cache-entry-count`

```crips
(cane cache-entry-count ((cache (view DnsCache))) -> Int)
```

Returns the number of entries currently stored, including expired entries not yet removed.

## `cache-clear!`

```crips
(cane cache-clear! ((cache (edit DnsCache))) -> ())
```

Replaces the cache's entry list with an empty list. Mutates the cache in place.

## `cache-save-file!`

```crips
(cane cache-save-file! ((cache (view DnsCache)) (path (view Text))) -> ())
```

Persists all entries with `expires-at` later than the current monotonic clock to `path`, trimming the path; an empty path is a no-op. Uses a best-effort filesystem lock at `<path>.lock` with shell commands, honoring `CRIPS_DNS_CACHE_LOCK_TIMEOUT_MS` (default `5000`) and `CRIPS_DNS_CACHE_LOCK_STALE_SEC` (default `30`); if the lock cannot be acquired, the function returns `()` without writing. Writes a textual `E|`/`R|` line format, converting remaining monotonic lifetimes to absolute Unix-millisecond expiry times; negative entries write no records. Write errors and lock cleanup failures are ignored, and no status is returned. In-memory expired entries are not removed.

## `cache-load-file`

```crips
(cane cache-load-file ((path (view Text))) -> DnsCache)
```

Loads a cache from `path`, returning a new `DnsCache`. An empty path, lock acquisition failure, or read error returns an empty cache. Uses the same shell-based lock protocol as `cache-save-file!`. Parses `E|` entry lines and following `R|` record lines, skipping malformed lines/records and entries whose stored Unix-millisecond expiry is not in the future; converts remaining lifetime back to monotonic expiry. Missing or empty validation defaults to `"insecure"`; malformed encoded tokens use empty/default values. Does not merge with any existing cache and does not panic.

## `cache-default-file`

```crips
(cane cache-default-file ((cfg (view DnsConfig))) -> Text)
```

Returns the default cache file path or `""`. Reads trimmed `CRIPS_DNS_CACHE_FILE`: exact values `"off"`, `"none"`, `"0"`, or `"false"` return `""`; any other non-empty value is returned as-is. Otherwise, if `HOME` is empty returns `""`; else returns `$HOME/.crips-dns-cache-<fingerprint>`, where the fingerprint is a non-cryptographic 32-bit hash of the config roots, default port, EDNS UDP size, and DNSSEC flag. Reads environment only; does not touch the filesystem.

## `parse-server-string`

```crips
(cane parse-server-string ((s (view Text)) (default-port Int)) -> DnsServer)
```

Parses one server endpoint string into a `DnsServer`, trimming whitespace and never failing. Supports bracketed IPv6 with optional port (`[host]:port`), bare IPv6 with multiple colons (host only, using `default-port`), and `host:port` with one colon. Missing or unparseable port text falls back to `default-port`; an empty host before a single colon causes the entire trimmed string to be returned as `host`. A bracketed string without `]` returns the whole trimmed string as `host` with `default-port`. Hostname resolution and port range validation are not performed; IPv6 zone suffixes are preserved in `host`.

## `fast-address`

```crips
(cane fast-address ((host (view Text))) -> (Maybe Text))
```

Attempts a fast local interpretation of `host` without DNS or network access. Returns `Some "127.0.0.1"` for `localhost` under normalized name comparison, `Some` with the trimmed input for a dotted-decimal IPv4 literal with four non-empty 1–3 digit parts each at most 255, or `Some` with canonicalized compressed IPv6 text (brackets stripped, lowercase hex, optional `%zone` preserved) for a valid IPv6 literal with an optional non-empty zone. Returns `None` for hostnames and malformed literals. Never fails or panics.

## `resolve-default`

```crips
(cane resolve-default ((host (view Text))) -> (Outcome Text Problem))
```

Resolves `host` to one address string using `config-default`'s timeout and a fresh uncancelled token. Literals and `localhost` return immediately via `fast-address`; otherwise loads the default cache file if configured, performs A resolution with AAAA fallback only on a NODATA error, saves the cache file, and returns `Ok` with the first address or `Err` with a problem message. Synchronous and blocking; uses env configuration and possibly cache file lock/read/write.

## `resolve-default-timeout`

```crips
(cane resolve-default-timeout ((host (view Text)) (timeout-ms Int)) -> (Outcome Text Problem))
```

Same as `resolve-default-cancel` with the supplied timeout and a fresh uncancelled token. The `fast-address` path is checked before timeout, so literals and `localhost` still succeed with a non-positive timeout; non-literal hosts with `timeout-ms <= 0` return `Err "timeout"`.

## `resolve-default-cancel`

```crips
(cane resolve-default-cancel ((host (view Text)) (timeout-ms Int) (cancel (view CancellationToken))) -> (Outcome Text Problem))
```

Resolves `host` to one address string with an explicit timeout and `CancellationToken`. Checks `fast-address` first (so literals and `localhost` succeed even if the token is already cancelled or the timeout is non-positive); then returns `Err "cancelled"` if the token is already requested or `Err "timeout"` if `timeout-ms <= 0`. Otherwise builds a config from `config-default` with the timeout override, loads/clears/saves the default cache file when configured, resolves A and falls back to AAAA only when the A attempt returns `"nodata"` (returning the first formatted address, or errors such as `"nodata"`, `"no A record"`, `"no AAAA record"`, `"nxdomain"`, `"timeout"`, `"cancelled"`, or DNSSEC bogus errors). Synchronous; cancellation is polled during network waits and resolution steps; cache-file operations may still block on lock shell commands.

## `resolve-type`

```crips
(cane resolve-type ((cfg (view DnsConfig)) (cache (edit DnsCache)) (host (view Text)) (qtype Int)) -> (Outcome (List DnsRecord) Problem))
```

Resolves `host` for an arbitrary type code `qtype` using `cfg` and mutable `cache`, returning the matching records as `Outcome` or an `Err` problem. Creates an uncancelled token and a deadline of `monotonic-ms + cfg.timeout-ms`. Serves live cached positive/negative entries (negative yields `"nxdomain"` for `RCODE-NXDOMAIN`, otherwise `"nodata"`), follows cached CNAMEs when appropriate, and otherwise performs iterative resolution from configured roots with UDP/EDNS (and TCP fallback on truncation, plus plain-query fallback for EDNS FORMERR/NOTIMP/BADVERS), CNAME chasing, delegation following, glue use or NS address resolution, retries, and per-query timeouts. When `cfg.dnssec` is true, validates the trust-anchor chain, RRsets, and negative proofs; bogus data returns `Err "dnssec bogus"` with detail retained for reports. Mutates `cache` with positive/negative entries (TTL capped at 86400 seconds, negative TTL from SOA minimum/TTL). Other errors include `"timeout"`, `"max depth exceeded"`, `"cname loop"`, server rcodes, malformed responses, and `"no nameserver address"`. Synchronous and blocking; the cache is not synchronized.

## `resolve-records`

```crips
(cane resolve-records ((cfg (view DnsConfig)) (cache (edit DnsCache)) (host (view Text)) (qtype Int)) -> (Outcome (List DnsRecord) Problem))
```

Alias for `resolve-type`: resolves `host` for `qtype` using `cfg` and mutating `cache`, with identical caching, iterative lookup, DNSSEC, and error behavior.

## `resolve-a`

```crips
(cane resolve-a ((cfg (view DnsConfig)) (cache (edit DnsCache)) (host (view Text))) -> (Outcome (List DnsRecord) Problem))
```

Resolves `host` for `TYPE-A` using `cfg` and mutating `cache`; equivalent to `resolve-type` with `TYPE-A`.

## `resolve-aaaa`

```crips
(cane resolve-aaaa ((cfg (view DnsConfig)) (cache (edit DnsCache)) (host (view Text))) -> (Outcome (List DnsRecord) Problem))
```

Resolves `host` for `TYPE-AAAA` using `cfg` and mutating `cache`; equivalent to `resolve-type` with `TYPE-AAAA`.

## `resolve-cached`

```crips
(cane resolve-cached ((cfg (view DnsConfig)) (cache (edit DnsCache)) (host (view Text)) (qtype Int)) -> (Outcome (List DnsRecord) Problem))
```

Alias for `resolve-type`, not a cache-only lookup: it returns live cached records on a hit but performs full iterative resolution on a cache miss using `cfg` and mutating `cache`.

## `resolve-address`

```crips
(cane resolve-address ((host (view Text))) -> (Outcome Text Problem))
```

Alias for `resolve-default`: fast-path literals/localhost or resolve to one address string with default configuration.

## `resolve-address-timeout`

```crips
(cane resolve-address-timeout ((host (view Text)) (timeout-ms Int)) -> (Outcome Text Problem))
```

Alias for `resolve-default-timeout`: resolves to one address string with the explicit total timeout and a fresh uncancelled token.

## `resolve-type-report`

```crips
(cane resolve-type-report ((cfg (view DnsConfig)) (cache (edit DnsCache)) (host (view Text)) (qtype Int)) -> DnsResolution)
```

Runs `resolve-type` with a fresh resolution state and returns a `DnsResolution` instead of an `Outcome`. On success returns the records, validation status (mapping `"unchecked"` to `"secure"`), `rcode` `0`, and empty error. On failure returns empty records, `rcode` `RCODE-NXDOMAIN` only when the error message is exactly `"nxdomain"` (else `0`), validation from the state (mapping `"unchecked"` to `"bogus"`), and the error message prefixed with `"dnssec bogus: "` plus state detail when a DNSSEC bogus detail exists. Mutates `cache`; never panics for resolution failures.

## `resolve-report`

```crips
(cane resolve-report ((cfg (view DnsConfig)) (cache (edit DnsCache)) (host (view Text))) -> DnsResolution)
```

Convenience alias for `resolve-type-report` with `TYPE-A`.

## `resolve-a-report`

```crips
(cane resolve-a-report ((cfg (view DnsConfig)) (cache (edit DnsCache)) (host (view Text))) -> DnsResolution)
```

Convenience alias for `resolve-type-report` with `TYPE-A`.

## `resolve-aaaa-report`

```crips
(cane resolve-aaaa-report ((cfg (view DnsConfig)) (cache (edit DnsCache)) (host (view Text))) -> DnsResolution)
```

Convenience alias for `resolve-type-report` with `TYPE-AAAA`.
