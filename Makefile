CC ?= cc
CFLAGS ?= -std=c11 -O2 -Wall -Wextra -Wno-unused-function -Wno-unused-variable -Wno-unused-label -Wno-implicit-fallthrough

TOOLS := build/crips-fmt build/crips-doc build/crips-prof build/crips-pkg build/crips-fuzz
APPS := build/apps/expr_compiler build/apps/sysutil build/apps/job_runner \
        build/apps/http_service build/apps/taskboard

.PHONY: all test benchmarks tools apps docs fuzz fmt-check clean

all: build/crips

build/crips: compiler/crips.c
	mkdir -p build
	$(CC) $(CFLAGS) -o $@ $<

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

docs: build/crips-doc
	./build/crips-doc -o docs/stdlib.md lib/*.crips

fmt-check: build/crips-fmt
	@for f in lib/*.crips tools/*.crips apps/*.crips examples/*.crips; do \
		./build/crips-fmt --check "$$f" >/dev/null || { echo "would reformat $$f"; exit 1; }; \
	done
	@echo "formatting check passed"

test: build/test-harness
	./build/test-harness ./build/crips

benchmarks: build/bench-runner
	./build/bench-runner ./build/crips

clean:
	rm -rf build
