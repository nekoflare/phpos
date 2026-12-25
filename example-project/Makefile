.PHONY: all clean run bench demo

APHP = ../compiler/target/debug/aphp

all: demo

demo: $(APHP) demo/main.php
	$(APHP) compile demo/main.php -o demo/main -O 3
	@echo "Compiled demo/main"
	@demo/main; echo "exit code: $$?"

bench: $(APHP) bench/bench.php
	cd bench && bash bench.sh

clean:
	rm -f demo/main bench/bench bench/bench_danger

$(APHP):
	cd ../compiler && cargo build
