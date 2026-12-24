# Hosting a crips package registry

This repository ships a built-in content-addressed registry server:
`crips serve-registry`. It supports:

- directory, `file://`, `http://`, and `https://` registries;
- SHA-256 content-addressed blobs and immutable package versions;
- built-in OpenSSL TLS (`--tls-cert` / `--tls-key`) with certificate
  verification on the client (optional custom CA via `CRIPS_CAFILE`);
- optional bearer-token authentication for writes (`PUT`) via `--token` or the
  `CRIPS_SERVE_TOKEN` environment variable; reads (`GET`) remain public;
- clients send `CRIPS_REGISTRY_TOKEN` as `Authorization: Bearer ...` on
  publish/update requests.

## Local TLS smoke run

```sh
openssl req -x509 -newkey rsa:2048 -nodes \
  -keyout key.pem -out cert.pem -days 365 \
  -subj "/CN=registry.example.com" \
  -addext "subjectAltName=DNS:registry.example.com"

CRIPS_SERVE_TOKEN=$(openssl rand -hex 32) \
  crips serve-registry /var/lib/crips-registry \
  --addr 0.0.0.0:8443 --tls-cert cert.pem --tls-key key.pem

CRIPS_CAFILE=/etc/crips/registry/cert.pem \
CRIPS_REGISTRY_TOKEN=<token> \
  crips publish ./mypkg --registry https://registry.example.com:8443
```

For production use, issue the certificate from a publicly trusted CA (for
example via Let's Encrypt) and distribute the matching trust chain normally;
`CRIPS_CAFILE` is intended for private CAs and test installations.

## systemd deployment

1. Create a `crips` system user and directories:

   ```sh
   useradd --system --home /var/lib/crips-registry --shell /usr/sbin/nologin crips
   install -d -o crips -g crips /var/lib/crips-registry
   install -d -m 750 /etc/crips/registry
   ```

2. Install the compiler binary at `/usr/local/bin/crips` and TLS files at
   `/etc/crips/registry/cert.pem` and `/etc/crips/registry/key.pem` (mode 600,
   owned by `root:crips` or `crips:crips`).

3. Create `/etc/crips/registry.env` with mode 600:

   ```sh
   CRIPS_SERVE_TOKEN=<random-long-token>
   ```

4. Install `deploy/crips-registry.service` as
   `/etc/systemd/system/crips-registry.service`, then run:

   ```sh
   systemctl daemon-reload
   systemctl enable --now crips-registry
   ```

5. Publish packages with `CRIPS_REGISTRY_TOKEN` set and add/search/install
   clients using `--registry https://registry.example.com:8443` (or
   `CRIPS_REGISTRY=https://registry.example.com:8443`).

## Network/reverse-proxy notes

The built-in server is single-threaded per connection and serves one request
per connection with `Connection: close`; it is suitable for small teams and
CI package distribution. For larger public deployments, place a TLS-terminating
reverse proxy or CDN in front and keep `--token`/`CRIPS_SERVE_TOKEN` enabled for
writes, or run the built-in TLS listener behind a TCP load balancer.

Actual public hosting, DNS, domain certificates, and credentials require
operator-owned infrastructure and are not included in this repository.
