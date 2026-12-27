CC ?= cc
CFLAGS ?= -std=c11 -O2 -Wall -Wextra -Wno-unused-function -Wno-unused-variable -Wno-unused-label -Wno-implicit-fallthrough
LDFLAGS ?=

STDLIB_ARCHIVE := build/stdlib.cripslib
STDLIB_EMBED := compiler/stdlib_embed.inc

TOOLS := build/crips-fmt build/crips-doc build/crips-prof build/crips-pkg build/crips-fuzz
APPS := build/apps/expr_compiler build/apps/sysutil build/apps/job_runner \
        build/apps/http_service build/apps/taskboard

.PHONY: all test benchmarks tools apps docs-check fuzz fmt-check clean

all: build/crips

build/crips-bootstrap: compiler/crips.c
	mkdir -p build
	$(CC) $(CFLAGS) -DCRIPS_NO_EMBEDDED_STDLIB -o $@ $<

$(STDLIB_ARCHIVE): build/crips-bootstrap $(wildcard lib/*.crips)
	./build/crips-bootstrap lib $(wildcard lib/*.crips) -o $@

$(STDLIB_EMBED): build/crips-bootstrap $(STDLIB_ARCHIVE)
	./build/crips-bootstrap embed-stdlib $(STDLIB_ARCHIVE) -o $@

build/crips: compiler/crips.c $(STDLIB_EMBED)
	mkdir -p build
	$(CC) $(CFLAGS) $(LDFLAGS) -o $@ compiler/crips.c

build/test-harness: tools/test.crips build/crips
	./build/crips tools/test.crips -o $@

build/bench-runner: benchmarks/runner.crips build/crips
	./build/crips benchmarks/runner.crips -o $@

tools: $(TOOLS)

build/crips-fmt: tools/fmt.crips build/crips
	./build/crips tools/fmt.crips -o $@

build/crips-doc: tools/doc.crips build/crips
	./build/crips tools/doc.crips -o $@

build/crips-prof: tools/prof.crips build/crips
	./build/crips tools/prof.crips -o $@

build/crips-pkg: tools/pkg.crips build/crips
	./build/crips tools/pkg.crips -o $@

build/crips-fuzz: tools/fuzz.crips build/crips
	./build/crips tools/fuzz.crips -o $@

fuzz: build/crips-fuzz
	./build/crips-fuzz --iterations=100 --seed=1

apps: $(APPS)

build/apps/%: apps/%.crips build/crips
	mkdir -p build/apps
	./build/crips $< -o $@

docs-check: build/crips-doc
	./build/crips-doc --check lib/*.crips
	@test ! -e docs/stdlib.md || { echo "docs/stdlib.md must not exist; reference Markdown lives under docs/reference/"; exit 1; }
	@test ! -e docs/reference/src || { echo "docs/reference/src must not exist; stdlib pages are maintained directly under docs/reference/stdlib/"; exit 1; }

fmt-check: build/crips-fmt
	@./build/crips-fmt --check lib/*.crips tools/*.crips apps/*.crips examples/*.crips > build/crips-fmt-check.log || { cat build/crips-fmt-check.log; exit 1; }
	@echo "formatting check passed"

test: build/test-harness docs-check
	./build/test-harness ./build/crips

benchmarks: build/bench-runner
	./build/bench-runner ./build/crips

clean:
	rm -rf build
