# aPHP Progress Tracker

## Status Legend

- `[x]` Done
- `[ ]` Not done
- `[~]` In progress
- `[!]` Blocked
- `[-]` Cancelled / Not planned

---

## Technology Stack

| Component | Choice | Notes |
|-----------|--------|-------|
| **Implementation language** | **Rust** | Memory safety, no GC, excellent tooling |
| **Backend** | **LLVM** (via `inkwell` crate) | Optimizations, multi-arch, DWARF, JIT |
| **Target architectures** | x86_64, ARM64, RISC-V (stretch) | Via LLVM backends |
| **Lexer/Parser** | Hand-written or `logos`/`nom` | Rust ecosystem has great parser tools |
| **Type checker** | Custom | Walk AST, build symbol table, infer/verify types |
| **Runtime library** | Rust + inline ASM | Reference counting, string ops, array ops, FFI helpers |
| **Build system** | `cargo` | Standard Rust toolchain |
| **Debug info** | DWARF via LLVM | Source maps, line tables |
| **Binary format** | ELF (Linux), Mach-O (macOS), PE (Windows) | Via LLVM target machines |

### Key Dependencies (planned)

```toml
[dependencies]
inkwell = { version = "0.10", features = ["llvm22-1"] }  # LLVM bindings
clap = "4.5"             # CLI argument parsing
miette = "7.0"           # Error reporting
anyhow = "1.0"           # Error handling
thiserror = "2.0"        # Custom error types
tracing = "0.1"          # Logging
```

---

## Phase 1: Documentation & Design

| # | Task | Status |
|---|------|--------|
| 1.1 | PHP documentation reference (`php_documentation.md`) | [x] |
| 1.2 | PHP AOT feasibility analysis | [x] |
| 1.3 | AOT subset specification (`aPHP_AOT_Subset.md`) | [x] |
| 1.4 | This progress tracker (`LIST.md`) | [x] |
| 1.5 | Design IR (intermediate representation) spec | [ ] |
| 1.6 | Design type system representation | [ ] |
| 1.7 | Design compilation pipeline architecture | [ ] |

## Phase 0: Project Setup

| # | Task | Status |
|---|------|--------|
| 0.1 | `cargo init` project structure | [x] |
| 0.2 | Add `inkwell` (LLVM) dependency | [x] |
| 0.3 | Add CLI parsing (`clap`) | [x] |
| 0.4 | Add error handling (`anyhow`, `thiserror`, `miette`) | [x] |
| 0.5 | Verify LLVM version detection (22.1.8) | [x] |
| 0.6 | Basic `aphp compile --help` working | [x] |
| 0.7 | CI pipeline (GitHub Actions) | [ ] |

## Phase 2: Lexer

| # | Task | Status |
|---|------|--------|
| 2.1 | Token definitions (keywords, operators, literals) | [x] |
| 2.2 | Lexer implementation | [x] |
| 2.3 | String interpolation handling | [x] |
| 2.4 | Numeric literal parsing (hex, octal, binary, float) | [x] |
| 2.5 | Error reporting (line:col) | [x] |
| 2.6 | Lexer tests | [x] |

## Phase 3: Parser

| # | Task | Status |
|---|------|--------|
| 3.1 | AST node definitions | [x] |
| 3.2 | Expression parser | [x] |
| 3.3 | Statement parser | [x] |
| 3.4 | Function parser | [x] |
| 3.5 | Class / interface / trait / enum parser | [x] |
| 3.5a | Abstract class / method parser | [x] |
| 3.5b | Static method / property parser | [x] |
| 3.5c | `ClassName::$prop` / `self::method()` parser | [x] |
| 3.6 | Namespace & use parser | [x] |
| 3.7 | Attribute parser | [ ] |
| 3.8 | Type declaration parser (union, intersection, nullable, DNF) | [x] |
| 3.9 | Include/require parser (static path validation) | [ ] |
| 3.10 | FFI declaration parser (`extern function`, `extern struct`) | [ ] |
| 3.11 | Error recovery & reporting | [ ] |
| 3.12 | Parser tests | [x] |
| 3.13 | `declare(strict_types=1)` parser (skip silently) | [x] |

## Phase 4: Type Checker

| # | Task | Status |
|---|------|--------|
| 4.1 | Symbol table / scope management | [ ] |
| 4.2 | Type inference engine | [ ] |
| 4.3 | Function signature checking | [ ] |
| 4.4 | Class / interface / trait resolution | [ ] |
| 4.5 | Inheritance validation | [ ] |
| 4.6 | Union / intersection type checking | [ ] |
| 4.7 | Banned construct detection (eval, $$var, etc.) | [ ] |
| 4.8 | `declare(strict_types=1)` enforcement | [ ] |
| 4.9 | Dynamic dispatch detection (excluded constructs) | [ ] |
| 4.10 | Include path resolution (compile-time) | [ ] |
| 4.11 | Attribute validation | [ ] |
| 4.12 | Type checker tests | [ ] |

## Phase 5: IR Generation

| # | Task | Status |
|---|------|--------|
| 5.1 | IR format definition | [x] |
| 5.2 | Scalar type IR (int, float, string, bool, null) | [x] |
| 5.3 | Array type IR (COW semantics) | [x] |
| 5.4 | Object type IR (vtable, property layout) | [x] |
| 5.4a | Abstract class IR (skip body compilation) | [x] |
| 5.4b | Static method IR (StaticCall, no $this) | [x] |
| 5.4c | Static property IR (StaticGet/StaticSet globals) | [x] |
| 5.5 | Function IR (calling convention, stack frame) | [x] |
| 5.6 | Closure IR (captured variables, environment) | [ ] |
| 5.7 | Control flow IR (if, loop, switch, match) | [x] |
| 5.8 | Exception IR (try/catch/finally unwinding) | [ ] |
| 5.9 | Reference counting IR (RcRetain, RcRelease, FreeAlloc) | [x] |
| 5.10 | FFI IR (extern function calls, pointer ops) | [ ] |
| 5.11 | Attribute IR | [ ] |
| 5.12 | IR tests | [x] |

## Phase 6: Optimizer

| # | Task | Status |
|---|------|--------|
| 6.1 | Constant folding | [ ] |
| 6.2 | Dead code elimination | [ ] |
| 6.3 | Function inlining | [ ] |
| 6.4 | Type-based optimization (skip vtable for final classes) | [ ] |
| 6.5 | Escape analysis (stack allocate when possible) | [x] |
| 6.5a | Stack-local optimization (malloc/free for non-escaping values) | [x] |
| 6.6 | Reference counting optimization (elide redundant inc/dec) | [ ] |
| 6.7 | String concatenation peephole | [ ] |
| 6.8 | Array optimization (packed arrays, typed arrays) | [ ] |
| 6.9 | Optimizer tests | [ ] |

## Phase 7: Code Generation

| # | Task | Status |
|---|------|--------|
| 7.1 | x86_64 backend | [x] |
| 7.2 | ARM64 backend | [ ] |
| 7.3 | RISC-V backend (stretch) | [ ] |
| 7.4 | Calling convention (System V AMD64, AAPCS64) | [x] |
| 7.5 | Register allocation | [x] |
| 7.6 | Stack frame management | [x] |
| 7.7 | Reference counting codegen (rc_alloc, rc_realloc, rc_release, free) | [x] |
| 7.8 | Exception unwinding codegen | [ ] |
| 7.9 | FFI call codegen | [ ] |
| 7.10 | Codegen tests | [x] |

## Phase 8: Linker & Runtime

| # | Task | Status |
|---|------|--------|
| 8.1 | Static linker (ELF / Mach-O / PE) | [x] |
| 8.2 | Runtime library (refcounting helpers — rc_alloc, rc_realloc, rc_retain, rc_release) | [x] |
| 8.3 | Runtime library (exception unwinding) | [ ] |
| 8.4 | Runtime library (memory allocation — userspace) | [ ] |
| 8.5 | Runtime library (memory allocation — kernel) | [ ] |
| 8.6 | ELF binary output | [ ] |
| 8.7 | Shared library output (.so / .dylib) | [ ] |
| 8.8 | Static library output (.a / .lib) | [ ] |
| 8.9 | Runtime library (PHP stdlib — php_stdlib.c, linked with binaries) | [x] |

## Phase 9: Standard Library

| # | Task | Status |
|---|------|--------|
| 9.1 | String functions (strlen, strpos, strtolower, strtoupper, substr, trim, str_repeat, str_contains, str_starts_with, str_ends_with, str_replace, strcmp, implode, explode) | [x] |
| 9.2 | Array functions (count, array_push, array_pop, array_keys, array_values, array_reverse, array_merge, array_slice, array_unique, array_sum, array_product, array_fill, array_search, in_array, array_key_exists, sort, range) | [x] |
| 9.3 | Math functions (abs, min, max, intdiv) | [x] |
| 9.4 | Type functions (is_int, is_string, is_array, is_bool, is_null, is_object, is_numeric, intval, strval, boolval) | [x] |
| 9.5 | I/O functions (userspace) | [ ] |
| 9.6 | JSON encode/decode | [ ] |
| 9.7 | Regex (PCRE) | [ ] |
| 9.8 | Date/time functions | [ ] |
| 9.9 | Kernel platform layer | [ ] |
| 9.10 | Codegen stdlib function name mapping (PHP→C) | [x] |
| 9.11 | `PrintStr` IR instruction for string-returning stdlib echo | [x] |
| 9.12 | php_stdlib.c compiled and linked | [x] |

## Phase 10: CLI & Tooling

| # | Task | Status |
|---|------|--------|
| 10.1 | `aphp compile` command | [x] |
| 10.2 | `aphp run` command (compile + execute) | [ ] |
| 10.3 | `aphp check` command (type check only) | [x] |
| 10.4 | Error message formatting | [ ] |
| 10.5 | Debug info generation (DWARF) | [ ] |
| 10.6 | Source map generation | [ ] |

## Phase 11: Testing & Validation

| # | Task | Status |
|---|------|--------|
| 11.1 | Unit test framework | [x] |
| 11.2 | Lexer tests | [x] |
| 11.3 | Parser tests | [x] |
| 11.4 | Type checker tests | [ ] |
| 11.5 | IR generation tests | [x] |
| 11.6 | Codegen tests (per architecture) | [x] |
| 11.7 | End-to-end tests (compile PHP → run binary) | [x] |
| 11.8 | Kernel boot test | [ ] |
| 11.9 | Performance benchmarks vs ZendVM | [ ] |

---

## Summary

| Phase | Total | Done | In Progress | Remaining |
|-------|-------|------|-------------|-----------|
| 0. Project Setup | 7 | 6 | 0 | 1 |
| 1. Documentation | 7 | 4 | 0 | 3 |
| 2. Lexer | 6 | 6 | 0 | 0 |
| 3. Parser | 13 | 12 | 0 | 1 |
| 4. Type Checker | 12 | 0 | 0 | 12 |
| 5. IR Generation | 13 | 12 | 0 | 1 |
| 6. Optimizer | 10 | 2 | 0 | 8 |
| 7. Code Generation | 11 | 7 | 0 | 4 |
| 8. Linker & Runtime | 9 | 4 | 0 | 5 |
| 9. Standard Library | 10 | 6 | 0 | 4 |
| 10. CLI & Tooling | 6 | 2 | 0 | 4 |
| 11. Testing | 9 | 6 | 0 | 3 |
| **Total** | **113** | **67** | **0** | **46** |

---

*Last updated: 2026-09-15*
