.PHONY: all run clean

APHP      = ../../compiler/target/debug/aphp
BUILD_DIR = build
LIB_FILES = $(wildcard lib/*.php)
COMBINED  = $(BUILD_DIR)/app.php
BIN       = $(BUILD_DIR)/someapp

all: $(BIN)

# aPHP compiles a single file — no include/require support — so this is where
# lib/*.php (extern declarations) and main.php (app logic) get stitched into
# one compilation unit. Each file keeps its own <?php for editor/linter
# happiness; we drop all but the first when concatenating.
$(COMBINED): main.php $(LIB_FILES) | $(BUILD_DIR)
	echo '<?php' > $(COMBINED)
	for f in $(LIB_FILES); do tail -n +2 $$f >> $(COMBINED); done
	tail -n +2 main.php >> $(COMBINED)

$(BIN): $(COMBINED) $(APHP)
	$(APHP) compile $(COMBINED) -o $(BIN) -O 3

$(BUILD_DIR):
	mkdir -p $(BUILD_DIR)

$(APHP):
	cd ../../compiler && cargo build

run: $(BIN)
	@./$(BIN)

clean:
	rm -rf $(BUILD_DIR)
