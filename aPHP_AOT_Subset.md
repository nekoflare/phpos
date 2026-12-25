# aPHP AOT Subset Specification

**Version:** 0.1.0 (Draft)
**PHP Baseline:** PHP 8.4+
**Goal:** Full AOT compilation to native machine code — no Zend VM, no interpreter, no JIT warmup
**Dual Target:** Userspace programs (CLI, daemons, services) + Kernel/bare-metal

---

## Table of Contents

1. [Design Principles](#design-principles)
2. [Allowed Language Features](#allowed-language-features)
3. [Hard-Banned Constructs](#hard-banned-constructs)
4. [Type System Rules](#type-system-rules)
5. [Memory Model](#memory-model)
6. [Standard Library Scope](#standard-library-scope)
7. [FFI & Pointer Model](#ffi--pointer-model)
8. [Compilation Pipeline](#compilation-pipeline)
9. [Kernel-Specific Considerations](#kernel-specific-considerations)
10. [Multi-File Compilation](#multi-file-compilation)

---

## Design Principles

1. **Full AOT** — All code is compiled ahead of time to native machine code. No runtime interpretation, no bytecode execution, no JIT compilation at runtime.
2. **No Zend VM** — The Zend Engine is not linked or used. Compiled programs run directly on the CPU.
3. **Hard Ban on Dynamic Constructs** — Any construct that cannot be resolved at compile time is a hard compile-time error. No fallbacks, no warnings, no opt-in dynamic bridges.
4. **Strict Typing Mandatory** — `declare(strict_types=1)` is enforced per file. No implicit type coercion.
5. **Deterministic Resource Management** — Reference counting by default. No garbage collector. Deterministic cleanup via `__destruct`.
6. **Kernel-Ready** — The subset must be expressible without any OS dependency. Userspace and kernel code share the same language core.

---

## Allowed Language Features

### 2.1 Scalars & Basic Types

| Type | Support | Notes |
|------|---------|-------|
| `int` | Full | 64-bit native. Hex `0xFF`, octal `0o755`, binary `0b1010`, digit separators `1_000_000` |
| `float` | Full | IEEE 754 double. `3.14`, `.5`, `1e-5`, `INF`, `NAN` |
| `string` | Full | Single-quoted, double-quoted (with interpolation), heredoc, nowdoc. Byte strings only (no mb_ prefix assumed) |
| `bool` | Full | `true`, `false` |
| `null` | Full | `null` literal only |
| `array` | Full | Indexed, associative, multidimensional. Copy-on-write semantics. |
| `object` | Full | Class instances. Properties, methods. |
| `callable` | Full | Closures, first-class callables, callable strings (resolved at compile time) |
| `iterable` | Full | Alias for `array\|Traversable` |
| `mixed` | Full | Any type. Must be narrowed before use. |
| `void` | Full | Return type only. |
| `never` | Full | Return type only. Function must not return. |
| `resource` | **Excluded** | No file descriptor abstraction at language level. I/O via FFI or platform layer. |

### 2.2 Advanced Types

| Type | Support | Notes |
|------|---------|-------|
| Union types `int\|string` | Full | Supported in params, returns, properties |
| Intersection types `A&B` | Full | Supported in params, returns, properties |
| Nullable types `?int` | Full | Syntactic sugar for `int\|null` |
| Literal types `42`, `"hello"` | Full | Supported in unions |
| DNF types `(A&B)\|null` | Full | PHP 8.2+ disjunctive normal form |
| Enum types | Full | Both unit and backed enums |
| Intersection in unions `(A&B)\|C` | Full | PHP 8.2+ |
| Relative class types `self`, `static`, `parent` | Full | |
| `__CLASS__`, `::class` | Full | Resolved at compile time |

### 2.3 OOP (Full Support)

| Feature | Support | Notes |
|---------|---------|-------|
| Classes | Full | Properties, methods, constants |
| Abstract classes | Full | Abstract methods and classes |
| Interfaces | Full | Including static interface methods (PHP 8.3+) |
| Traits | Full | `use`, `as`, `insteadof`, conflict resolution |
| Enums | Full | Unit and backed. Methods, constants, implements. |
| Inheritance | Full | Single inheritance chain |
| `extends` / `implements` | Full | |
| Visibility | Full | `public`, `protected`, `private` |
| Asymmetric visibility | Full | `public private(set) int $x` (PHP 8.4) |
| `readonly` properties | Full | |
| `readonly` classes | Full | PHP 8.2+ |
| Constructor property promotion | Full | |
| Property hooks | Full | `get`/`set` bodies (PHP 8.4) |
| `self` / `parent` / `static` dispatch | Full | |
| `::class` reflection | Full | `ClassName::class`, `$obj::class` |
| `final` classes / methods | Full | |
| `clone` | Full | Shallow copy, `__clone` hook |
| Static properties / methods | Full | |
| Typed properties | Full | |
| Typed class constants | Full | PHP 8.3+ |
| Magic methods | Full | `__construct`, `__destruct`, `__toString`, `__get`, `__set`, `__isset`, `__unset`, `__call`, `__callStatic`, `__invoke`, `__clone`, `__serialize`, `__unserialize`, `__debugInfo` |
| `new` expressions | Full | Including `new self()`, `new static()`, `new parent()` |
| Dynamic property access | **Excluded** | `$obj->{$name}` — cannot resolve at compile time |
| Dynamic method calls | **Excluded** | `$obj->$method()` — cannot resolve at compile time |
| Anonymous classes | **Excluded** | Require named classes for AOT |
| **Anonymous classes** | **Excluded** | |

### 2.4 Functions

| Feature | Support | Notes |
|---------|---------|-------|
| Typed parameters | Full | Mandatory in practice (strict types) |
| Typed return types | Full | Including `void`, `never`, `mixed` |
| Default parameter values | Full | Scalar literals, const expressions, `null` |
| Variadic parameters `...$args` | Full | |
| Named arguments | Full | Compile-time resolved |
| Pass by reference `&$var` | Full | |
| By-reference returns | Full | |
| First-class callables | Full | `strlen(...)`, `Class::method(...)` |
| Closures | Full | With `use()` captures (value and reference) |
| Arrow functions | Full | `fn($x) => $x * 2` |
| Static closures | Full | `static fn() => ...` |
| `Closure::bind` / `bindTo` | Full | |
| `Closure::call` | Full | |
| Union/intersection param types | Full | |
| DNF param types | Full | |
| **Dynamic `call_user_func`** | **Excluded** | Use first-class callables instead |
| **`func_get_args()`** | **Excluded** | Use `...$args` |
| **`func_num_args()`** | **Excluded** | Use `...$args` |
| **Variable functions `$func()`** | **Excluded** | Cannot resolve at compile time |

### 2.5 Control Structures

| Feature | Support | Notes |
|---------|---------|-------|
| `if` / `elseif` / `else` | Full | |
| `switch` / `case` | Full | |
| `match` expression | Full | Strict comparison |
| `for` | Full | |
| `while` | Full | |
| `do-while` | Full | |
| `foreach` | Full | By-value and by-reference |
| `break` / `continue` | Full | Multi-level with labels |
| `return` | Full | |
| `goto` | Full | |
| Alternative syntax (`if():`, `endif;`) | Full | Useful for templates |
| `declare()` | Full | `strict_types=1` enforced. `ticks` excluded. |

### 2.6 Operators

| Category | Operators | Support |
|----------|-----------|---------|
| Arithmetic | `+`, `-`, `*`, `/`, `%`, `**` | Full |
| Increment/Decrement | `++`, `--` (pre and post) | Full |
| Assignment | `=`, `+=`, `-=`, `*=`, `/=`, `.=`, `%=`, `**=`, `&=`, `\|=`, `^=`, `<<=`, `>>=` | Full |
| Comparison | `==`, `!=`, `===`, `!==`, `<`, `>`, `<=`, `>=`, `<=>` | Full |
| Logical | `&&`, `\|\|`, `!`, `and`, `or`, `xor` | Full |
| Bitwise | `&`, `\|`, `^`, `~`, `<<`, `>>` | Full |
| String | `.`, `.=` | Full |
| Array | `+` (union) | Full |
| Null coalescing | `??`, `??=` | Full |
| Spaceship | `<=>` | Full |
| Type | `instanceof` | Full |
| Ternary | `?:`, `?->` (nullsafe) | Full |
| Error control | `@` | **Excluded** — no silent error suppression |
| Execution | `` `cmd` `` | **Excluded** — use FFI/system calls |

### 2.7 Constants & Literals

| Feature | Support | Notes |
|---------|---------|-------|
| `const` | Full | |
| `define()` | Full | Runtime constant definition (compile-time resolved if possible) |
| Magic constants | Full | `__LINE__`, `__FILE__`, `__DIR__`, `__FUNCTION__`, `__CLASS__`, `__TRAIT__`, `__METHOD__`, `__NAMESPACE__` |
| Numeric literals | Full | Decimal, hex `0x`, octal `0o`, binary `0b`, scientific `1e5`, digit separators |
| String literals | Full | Single, double, heredoc, nowdoc, interpolation |
| Array literals | Full | `[1, 2, 3]`, `["key" => "value"]` |
| `match` literals | Full | |

### 2.8 Namespaces

| Feature | Support | Notes |
|---------|---------|-------|
| Namespace declaration | Full | |
| Sub-namespaces | Full | |
| Multiple namespaces per file | Full | |
| `use` imports | Full | Classes, functions, constants |
| Aliasing | Full | `use Foo\Bar as Baz` |
| Group imports | Full | `use Foo\{A, B, C}` |
| `namespace` keyword | Full | |
| `__NAMESPACE__` | Full | |
| Global fallback | Full | Functions/constants fallback to global space |

### 2.9 Attributes

| Feature | Support | Notes |
|---------|---------|-------|
| `#[Attribute]` | Full | On classes, methods, properties, parameters, constants |
| `ReflectionClass::getAttributes()` | Full | |
| `ReflectionAttribute::newInstance()` | Full | |
| Built-in attributes | Full | `#[Override]`, `#[Deprecated]`, `#[AllowDynamicProperties]`, `#[SensitiveParameter]`, `#[NoDiscard]` |
| User-defined attributes | Full | |
| Attribute targets | Full | `TARGET_CLASS`, `TARGET_METHOD`, etc. |

### 2.10 Error Handling

| Feature | Support | Notes |
|---------|---------|-------|
| `try` / `catch` / `finally` | Full | |
| `throw` | Full | |
| Exception hierarchy | Full | `Exception`, `RuntimeException`, `LogicException`, etc. |
| Error hierarchy | Full | `Error`, `TypeError`, `ValueError`, etc. |
| Custom exceptions | Full | Extend `Exception` or `Error` |
| `Throwable` interface | Full | |

### 2.11 Includes

| Feature | Support | Notes |
|---------|---------|-------|
| `include` | Full | Compile-time resolved paths only |
| `require` | Full | Compile-time resolved paths only |
| `include_once` | Full | Compile-time resolved paths only |
| `require_once` | Full | Compile-time resolved paths only |
| Dynamic includes (`include $file`) | **Excluded** | Path must be a literal or const expression |
| `__autoload` / `spl_autoload` | Full | With static classmap only |

---

## Hard-Banned Constructs

The following constructs result in a **compile-time error**. No exceptions, no opt-in, no fallback.

### Dynamic Code Execution

```php
eval($code);                    // BANNED: dynamic code execution
create_function($args, $code);  // BANNED: removed in PHP 8.0
assert($code);                  // BANNED: can execute code with string assertion
preg_replace('/.../e', ...);    // BANNED: /e modifier executes replacement
```

### Dynamic Variables

```php
$$var;                          // BANNED: variable variables
$$var['key'];                   // BANNED: variable variables
${expr};                        // BANNED: variable variables
$GLOBALS;                       // BANNED: superglobal (use explicit globals)
```

### Dynamic Dispatch

```php
call_user_func($func, ...);     // BANNED: use first-class callables
call_user_func_array($func, $args); // BANNED: use first-class callables
$func();                        // BANNED: variable functions
$obj->$method();                // BANNED: dynamic method calls
$class::$method();              // BANNED: dynamic static calls
$obj->{$name}();                // BANNED: dynamic dispatch
```

### Dynamic Introspection

```php
get_defined_vars();             // BANNED: local scope introspection
debug_backtrace();              // BANNED: runtime stack introspection
debug_print_backtrace();        // BANNED: runtime stack introspection
get_class();                    // BANNED: use $obj::class or ::class
get_parent_class();             // BANNED: use ParentClass::class
get_class_methods($class);      // BANNED: use Reflection at compile time
get_class_vars($class);         // BANNED: use Reflection at compile time
get_declared_classes();         // BANNED: runtime class discovery
get_declared_interfaces();      // BANNED: runtime interface discovery
get_declared_traits();          // BANNED: runtime trait discovery
```

### Dynamic Variables & Extraction

```php
extract($array);                // BANNED: creates variables from array keys
compact($var1, $var2);          // BANNED: creates array from variable names
```

### Web Superglobals (Kernel-Incompatible)

```php
$_GET;                          // BANNED
$_POST;                         // BANNED
$_SERVER;                       // BANNED (use platform layer)
$_FILES;                        // BANNED
$_COOKIE;                       // BANNED
$_SESSION;                      // BANNED (use platform layer)
$_REQUEST;                      // BANNED
$_ENV;                          // BANNED (use platform layer)
$http_response_header;          // BANNED
$php_errormsg;                  // BANNED
```

### Error Suppression & Output

```php
@expression;                    // BANNED: no silent error suppression
echo/print in kernel mode       // BANNED: use platform write syscall
```

### Other Banned Constructs

```php
`shell command`;                // BANNED: backtick execution
shell_exec($cmd);               // BANNED
exec($cmd);                     // BANNED
system($cmd);                   // BANNED
passthru($cmd);                 // BANNED
proc_open($cmd);                // BANNED
popen($cmd);                    // BANNED
pclose($fp);                    // BANNED
dl($ext);                       // BANNED: dynamic extension loading
```

---

## Type System Rules

### Mandatory Strict Types

Every file MUST begin with:
```php
declare(strict_types=1);
```

The compiler enforces this. Files without this declaration are rejected.

### No Implicit Coercion

```php
function add(int $a, int $b): int {
    return $a + $b;
}

add("1", "2");  // COMPILE ERROR: string passed to int parameter
add(1.5, 2.5);  // COMPILE ERROR: float passed to int parameter
```

### Type Inference

The compiler infers types where possible:

```php
$x = 42;          // inferred as int
$y = $x + 1;      // inferred as int
$s = "hello";     // inferred as string
$arr = [1, 2, 3]; // inferred as array{int, int, int}
```

### Type Narrowing

```php
function process(int|string $value): string {
    if (is_int($value)) {
        // $value is int here
        return "Integer: " . (string)$value;
    }
    // $value is string here
    return "String: $value";
}
```

### Union Type Compilation

Union types are compiled as tagged values (similar to zval but without Zend overhead):

```
type tag (8 bits) + value (64 bits)
```

### Intersection Type Compilation

Intersection types are verified at compile time. The compiler ensures the object implements all required interfaces.

---

## Memory Model

### Reference Counting (Default)

All values use reference counting. When the reference count reaches zero, the value is freed immediately.

```php
$a = [1, 2, 3];  // refcount = 1
$b = $a;          // refcount = 2 (copy-on-write)
$b[] = 4;         // COW: $a still [1,2,3], $b is [1,2,3,4]
unset($b);        // refcount of [1,2,3] back to 1
unset($a);        // refcount = 0, freed
```

### No Garbage Collector

There is **no cycle collector**. Circular references must be broken manually:

```php
// BAD: circular reference, memory leak
$a = [];
$b = [];
$a[] = &$b;
$b[] = &$a;

// GOOD: break the cycle
$a = [];
$b = [];
$a[] = &$b;
$b[] = &$a;
unset($a); // or $b — break the cycle explicitly
```

### Deterministic Destruction

Objects are destroyed immediately when their last reference is removed:

```php
{
    $obj = new ResourceHolder();
    // ... use $obj ...
} // $obj->__destruct() called HERE, not later
```

### implications for Kernel

- No stop-the-world GC pauses
- No allocation during destruction
- Deterministic resource cleanup
- Stack-allocated values where possible

---

## Standard Library Scope

### Core Functions (Always Available)

#### String Functions
```
strlen, strpos, strrpos, substr, str_replace, str_contains, str_starts_with,
str_ends_with, strtolower, strtoupper, ucfirst, lcfirst, ucwords, trim, ltrim,
rtrim, explode, implode, sprintf, number_format, nl2br, htmlspecialchars,
html_entity_decode, str_pad, str_repeat, str_split, str_word_count,
strrev, strcasecmp, strcmp, substr_count, substr_replace, chunk_split,
wordwrap, addcslashes, stripslashes, quotemeta, crc32, md5, sha1,
base64_decode, base64_encode, bin2hex, hex2bin, ord, chr, rawurlencode,
rawurldecode, urldecode, urlencode, parse_url
```

#### Array Functions
```
count, array_push, array_pop, array_shift, array_unshift, array_merge,
array_combine, array_keys, array_values, array_flip, array_reverse,
array_slice, array_splice, array_map, array_filter, array_reduce,
array_walk, array_search, array_key_exists, array_unique, array_diff,
array_intersect, array_chunk, array_column, array_pad, array_fill,
array_sum, array_product, array_rand, range, sort, rsort, asort,
arsort, ksort, krsort, usort, uasort, uksort, in_array, current, key,
next, prev, reset, end, shuffle, array_is_list, array_any, array_all,
array_find, array_key_first, array_key_last
```

#### Math Functions
```
abs, ceil, floor, round, sqrt, pow, exp, log, log10, log2, sin, cos,
tan, atan, atan2, pi, min, max, fmod, intdiv, mt_rand, rand, random_int,
hexdec, decbin, dechex, decoct, bindec, octdec, base_convert, deg2rad,
rad2deg, is_finite, is_infinite, is_nan, hypot, sinh, cosh, tanh, clamp
```

#### Type Functions
```
is_int, is_float, is_string, is_bool, is_null, is_array, is_object,
is_callable, is_iterable, is_numeric, is_scalar, is_resource,
intval, floatval, strval, boolval, settype, gettype, var_export
```

#### I/O Functions
```
fopen, fclose, fread, fwrite, fgets, fgetc, feof, fseek, ftell, rewind,
file, file_get_contents, file_put_contents, readfile, tempnam, tmpfile,
touch, unlink, rename, copy, mkdir, rmdir, is_dir, is_file, is_readable,
is_writable, filesize, filetype, basename, dirname, pathinfo, realpath,
getcwd, chdir, glob, scandir, closedir, opendir, readdir, rewinddir
```

#### JSON Functions
```
json_encode, json_decode, json_last_error, json_last_error_msg, json_validate
```

#### Regex Functions
```
preg_match, preg_match_all, preg_replace, preg_replace_callback, preg_split
```

#### Date/Time Functions
```
time, microtime, hrtime, date, strtotime, mktime, checkdate,
date_create, date_create_immutable, date_format, date_diff,
date_add, date_sub, date_interval_create_from_date_string,
timezone_open, timezone_get_offset, timezone_identifiers_list
```

#### Error Functions
```
trigger_error, error_reporting, set_error_handler, set_exception_handler
```

### Kernel-Specific Additions

These functions are available only when targeting kernel/bare-metal:

```php
// Memory
kernel_alloc(int $size): ptr;
kernel_free(ptr $ptr): void;
kernel_memcpy(ptr $dest, ptr $src, int $size): void;
kernel_memset(ptr $dest, int $value, int $size): void;

// Port I/O
kernel_outb(int $port, int $value): void;
kernel_inb(int $port): int;
kernel_outw(int $port, int $value): void;
kernel_inw(int $port): int;
kernel_outl(int $port, int $value): void;
kernel_inl(int $port): int;

// Interrupts
kernel_idt_set_entry(int $vector, callable $handler, int $dpl): void;
kernel_idt_load(): void;
kernel_sti(): void;
kernel_cli(): void;

// Screen (VGA text mode, framebuffer, etc.)
kernel_vga_write(int $x, int $y, string $char, int $color): void;
kernel_framebuffer_write(int $x, int $y, int $color): void;

// GDT/TSS
kernel_gdt_install(): void;
kernel_tss_install(int $stack0): void;
```

### Excluded from Kernel Mode

```
// Filesystem (unless via FFI to disk driver)
fopen, fclose, fread, fwrite, file, file_get_contents, file_put_contents

// Process control
pcntl_fork, pcntl_exec, pcntl_wait, pcntl_signal

// Networking (unless via FFI to network driver)
socket_*, stream_*, curl_*

// Sessions
session_*

// Output buffering
ob_*
```

---

## FFI & Pointer Model

### Pointer Types

```php
// Pointer to int
$ptr: ptr<int>;

// Null pointer
$ptr: ptr_null();

// Pointer arithmetic
$next = ptr_offset($ptr, 4);  // offset by 4 bytes

// Read/write via pointer
$value = ptr_get($ptr);
ptr_set($ptr, $value);

// Type-safe pointer casting
$intPtr = ptr_cast<int>($rawPtr);
```

### FFI Declarations

```php
// Import C function
extern function malloc(int $size): ptr;
extern function free(ptr $ptr): void;
extern function memcpy(ptr $dest, ptr $src, int $n): ptr;

// Import C struct
extern struct ScreenBuffer {
    public ptr $buffer;
    public int $width;
    public int $height;
};

// Import C constant
extern const int VGA_WIDTH;
extern const int VGA_HEIGHT;

// Import C block (multiple declarations)
extern block {
    function puts(const char $str): int;
    function strlen(const char $str): int;
}
```

### Pointer Safety

- Pointers are not null by default. Use `ptr<T>|null` for nullable pointers.
- Pointer arithmetic is bounds-checked in debug mode.
- Dangling pointers are detected in debug mode via reference tracking.

---

## Compilation Pipeline

```
PHP Source (.php)
    ↓
Lexer (tokens)
    ↓
Parser (AST)
    ↓
Type Checker (verify strict types, resolve symbols)
    ↓
IR Generation (intermediate representation)
    ↓
Optimizer (constant folding, dead code elimination, inlining)
    ↓
Code Generation (target architecture: x86_64, ARM64, RISC-V)
    ↓
Assembler (native object files)
    ↓
Linker (static linking, no runtime dependencies)
    ↓
Native Binary / Shared Library / Static Library
```

### Entry Points

```php
// CLI entry point
function main(): int {
    echo "Hello, World!\n";
    return 0;
}

// Kernel entry point
function _start(): void {
    // No OS available here
    // Direct hardware access via FFI
}
```

---

## Kernel-Specific Considerations

### No Standard Library Dependencies

Kernel code cannot use functions that depend on the OS:
- No `file_*` functions (use disk driver via FFI)
- No `pcntl_*` functions (no process control)
- No `curl_*` or `socket_*` (use network driver via FFI)
- No `session_*` (no sessions)
- No `ob_*` (no output buffering)

### Memory Layout

```php
// Kernel code must define its own memory layout
// The compiler provides no heap by default

extern function kernel_alloc(int $size): ptr;
extern function kernel_free(ptr $ptr): void;

// Stack-allocated values are preferred
function process_data(): void {
    $buffer = stack_alloc(1024);  // compiler intrinsic
    // ... use $buffer ...
    // automatically freed when function returns
}
```

### Interrupt Handling

```php
#[InterruptHandler(32)]  // IRQ 0 - Timer
function timer_handler(): void {
    // Handle timer interrupt
}

#[InterruptHandler(33)]  // IRQ 1 - Keyboard
function keyboard_handler(): void {
    // Handle keyboard interrupt
}
```

### Boot Sequence

```php
// Kernel entry point
function _start(): void {
    // 1. Set up GDT
    kernel_gdt_install();

    // 2. Set up IDT
    kernel_idt_set_entry(0, @divide_by_zero_handler, 0);
    kernel_idt_set_entry(32, @timer_handler, 0);
    kernel_idt_set_entry(33, @keyboard_handler, 0);
    kernel_idt_load();

    // 3. Enable interrupts
    kernel_sti();

    // 4. Enter main loop
    kernel_main();
}
```

---

## Multi-File Compilation

### Static Resolution

All `include`/`require` paths must resolve at compile time:

```php
// ALLOWED: literal path
require_once 'config.php';

// ALLOWED: const expression
const BASE_PATH = '/app';
require_once BASE_PATH . '/config.php';

// BANNED: dynamic path
require_once $configFile;  // COMPILE ERROR
```

### Autoloading

```php
// Static classmap autoloading
spl_autoload_register(function (string $class): void {
    $map = [
        'App\Models\User' => '/app/src/Models/User.php',
        'App\Services\Auth' => '/app/src/Services/Auth.php',
    ];
    if (isset($map[$class])) {
        require_once $map[$class];
    }
});
```

### Compilation Modes

1. **Single-file mode**: `aphp compile app.php -o app`
2. **Project mode**: `aphp compile --entry src/main.php --src src/ -o app`

---

*Document version: 0.1.0 — Draft*
*Last updated: 2026-09-13*
