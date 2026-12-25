# PHP Documentation Reference

**PHP: Hypertext Preprocessor**
A widely-used open source general-purpose scripting language, especially suited for web development.

---

## Table of Contents

1. [Basic Syntax](#basic-syntax)
2. [Types](#types)
3. [Variables](#variables)
4. [Constants](#constants)
5. [Expressions & Operators](#expressions--operators)
6. [Control Structures](#control-structures)
7. [Functions](#functions)
8. [Classes and Objects](#classes-and-objects)
9. [Namespaces](#namespaces)
10. [Enumerations](#enumerations)
11. [Errors & Exceptions](#errors--exceptions)
12. [Generators](#generators)
13. [Attributes](#attributes)
14. [Predefined Variables (Superglobals)](#predefined-variables-superglobals)
15. [Predefined Interfaces & Classes](#predefined-interfaces--classes)

---

## Basic Syntax

### PHP Tags

```php
<?php
// PHP code
?>
```

Short tags (if enabled):
```php
<? echo "Hello"; ?>
```

### Escaping from HTML

```php
<p>This will be displayed as HTML.</p>
<?php echo "This is PHP."; ?>
<p>Back to HTML.</p>
```

### Instruction Separation

```php
<?php
statement1;
statement2;
statement3;
?>
```

### Comments

```php
<?php
// Single-line comment

# Single-line comment (shell-style)

/*
   Multi-line
   comment
*/

/**
 * PHPDoc comment (used by documentation generators)
 */
?>
```

---

## Types

### Type System Overview

PHP supports the following types:

| Type | Description |
|------|-------------|
| `null` | Special type with only one value: `null` |
| `bool` | `true` or `false` |
| `int` | Integer numbers |
| `float` | Floating-point numbers |
| `string` | Sequences of characters |
| `array` | Collections of values |
| `object` | Instances of classes |
| `resource` | External resources (e.g., database connections) |
| `callable` | Functions or closures |
| `mixed` | Any type |
| `void` | No return value |
| `never` | Function will never return |

### NULL

```php
$x = null;
var_dump($x); // NULL
```

### Booleans

```php
$a = true;
$b = false;

if ($a) {
    echo "True";
}
```

### Integers

```php
$a = 123;        // Decimal
$b = 0123;       // Octal (decimal 83)
$c = 0x1A;       // Hexadecimal (decimal 26)
$d = 0b11111111; // Binary (decimal 255)

var_dump($a); // int(123)
```

### Floating-Point Numbers

```php
$pi = 3.14159;
$exp = 1.2e3;    // 1200
$neg = -1.0e2;   // -100

var_dump($pi); // float(3.14159)
```

### Strings

```php
// Single-quoted (no variable interpolation)
$name = 'World';
$greeting = 'Hello, ' . $name;

// Double-quoted (variable interpolation allowed)
$greeting = "Hello, $name!";
$greeting = "Hello, {$name}!";

// Heredoc
$html = <<<HTML
<div>
    <p>Hello, $name!</p>
</div>
HTML;

// Nowdoc (no interpolation)
$raw = <<<'TEXT'
This is $not interpolated.
TEXT;

// String functions
strlen("Hello");           // 5
strtoupper("hello");       // "HELLO"
strtolower("HELLO");       // "hello"
strpos("Hello World", "World"); // 6
substr("Hello World", 6);  // "World"
str_replace("World", "PHP", "Hello World"); // "Hello PHP"
trim("  hello  ");         // "hello"
explode(",", "a,b,c");     // ["a", "b", "c"]
implode(",", ["a","b"]);   // "a,b"
sprintf("Hello %s!", $name); // "Hello World!"
```

### Numeric Strings

```php
$num = "123";
var_dump(is_numeric($num)); // true

$float = "3.14";
var_dump((float)$float); // 3.14
```

### Arrays

```php
// Indexed array
$fruits = ["Apple", "Banana", "Cherry"];
echo $fruits[0]; // "Apple"

// Associative array
$person = [
    "name" => "John",
    "age"  => 30,
    "city" => "New York"
];
echo $person["name"]; // "John"

// Multidimensional array
$matrix = [
    [1, 2, 3],
    [4, 5, 6],
    [7, 8, 9]
];

// Array functions
count($fruits);          // 3
array_push($fruits, "Date");
array_pop($fruits);
array_merge($arr1, $arr2);
array_map(fn($x) => $x * 2, [1, 2, 3]); // [2, 4, 6]
array_filter($arr, fn($x) => $x > 2);
array_reduce($arr, fn($carry, $x) => $carry + $x, 0);
sort($fruits);
in_array("Apple", $fruits);
array_key_exists("name", $person);
array_keys($person);   // ["name", "age", "city"]
array_values($person); // ["John", 30, "New York"]
```

### Objects

```php
class Person {
    public string $name;
    public int $age;

    public function __construct(string $name, int $age) {
        $this->name = $name;
        $this->age = $age;
    }

    public function greet(): string {
        return "Hello, I'm {$this->name}";
    }
}

$person = new Person("Alice", 25);
echo $person->greet(); // "Hello, I'm Alice"
```

### Resources

```php
$file = fopen("test.txt", "r");
// $file is a resource
fclose($file);
```

---

## Variables

### Basics

```php
// Variable names start with $
$variable = "value";
$counter = 10;
$is_valid = true;

// Variable variables
$varName = "hello";
$$varName = "world"; // $hello = "world"
echo $$varName; // "world"

// Variable variables (braces)
${'hello'} = "world";
echo ${'hello'}; // "world"
```

### Variable Scope

```php
$global = "I'm global";

function test() {
    // Local scope - cannot access $global
    $local = "I'm local";
    echo $global; // Notice: Undefined variable

    // Use 'global' keyword to access
    global $global;
    echo $global; // "I'm global"

    // Or use $GLOBALS superglobal
    echo $GLOBALS['global'];
}

// Static variables (retain value between calls)
function counter() {
    static $count = 0;
    $count++;
    return $count;
}

counter(); // 1
counter(); // 2
counter(); // 3
```

---

## Constants

### Syntax

```php
// define() function
define("MY_CONSTANT", "Hello");
echo MY_CONSTANT; // "Hello"

// const keyword (compile-time)
const ANOTHER_CONSTANT = 42;
echo ANOTHER_CONSTANT; // 42

// Constant arrays
define("COLORS", ["red", "green", "blue"]);
echo COLORS[0]; // "red"
```

### Magic Constants

| Constant | Description |
|----------|-------------|
| `__LINE__` | Current line number |
| `__FILE__` | Full path and filename |
| `__DIR__` | Directory of the file |
| `__FUNCTION__` | Function name |
| `__CLASS__` | Class name |
| `__TRAIT__` | Trait name |
| `__METHOD__` | Method name |
| `__NAMESPACE__` | Current namespace |

```php
echo __FILE__;    // /path/to/file.php
echo __LINE__;    // 42
echo __DIR__;     // /path/to
echo __CLASS__;   // MyClass
echo __METHOD__;  // MyClass::myMethod
```

---

## Expressions & Operators

### Arithmetic Operators

```php
$x = 10 + 5;   // 15  (Addition)
$x = 10 - 5;   // 5   (Subtraction)
$x = 10 * 5;   // 50  (Multiplication)
$x = 10 / 3;   // 3.333... (Division)
$x = 10 % 3;   // 1   (Modulus)
$x = 10 ** 3;  // 1000 (Exponentiation)
```

### Increment/Decrement

```php
$a = 5;
$a++;      // $a = 6 (post-increment)
++$a;      // $a = 7 (pre-increment)
$a--;      // $a = 6 (post-decrement)
--$a;      // $a = 5 (pre-decrement)
```

### Assignment Operators

```php
$x = 10;     // Basic assignment
$x += 5;     // $x = $x + 5
$x -= 3;     // $x = $x - 3
$x *= 2;     // $x = $x * 2
$x /= 4;     // $x = $x / 4
$x %= 3;     // $x = $x % 3
$x .= "hi";  // $x = $x . "hi" (string concatenation)
$x **= 2;    // $x = $x ** 2
$x &= 0xFF;  // Bitwise AND assignment
$x |= 0x01;  // Bitwise OR assignment
$x ^= 0x01;  // Bitwise XOR assignment
$x <<= 2;    // Left shift assignment
$x >>= 2;    // Right shift assignment
```

### Comparison Operators

```php
$x == $y;    // Equal (loose)
$x === $y;   // Identical (strict, type + value)
$x != $y;    // Not equal (loose)
$x !== $y;   // Not identical (strict)
$x <> $y;    // Not equal (alias of !=)
$x < $y;     // Less than
$x > $y;     // Greater than
$x <= $y;    // Less than or equal
$x >= $y;    // Greater than or equal
$x <=> $y;   // Spaceship (returns -1, 0, or 1)
```

### Logical Operators

```php
$x && $y;    // Logical AND
$x || $y;    // Logical OR
!$x;         // Logical NOT
$x and $y;   // Logical AND (lower precedence)
$x or $y;    // Logical OR (lower precedence)
$x xor $y;   // Logical XOR
```

### String Operators

```php
$greeting = "Hello" . " " . "World"; // Concatenation
$greeting .= "!";                    // Concatenation assignment
```

### Array Operators

```php
$a + $b;     // Union (merges arrays, $a values override)
$a == $b;    // Equality
$a === $b;   // Identity
$a != $b;    // Inequality
$a <> $b;    // Inequality
$a !== $b;   // Non-identity
```

### Null Coalescing & Other Operators

```php
// Null coalescing
$username = $_GET['user'] ?? 'guest';

// Null coalescing assignment (PHP 7.4+)
$username ??= 'guest';

// Spaceship operator
$result = 5 <=> 3;  // 1 (5 > 3)
$result = 5 <=> 5;  // 0
$result = 5 <=> 7;  // -1 (5 < 7)

// Match expression
$status = match($code) {
    200, 304 => "OK",
    404 => "Not Found",
    500 => "Server Error",
    default => "Unknown",
};
```

---

## Control Structures

### if/elseif/else

```php
if ($score >= 90) {
    echo "A";
} elseif ($score >= 80) {
    echo "B";
} elseif ($score >= 70) {
    echo "C";
} else {
    echo "F";
}
```

### Alternative Syntax

```php
<?php if ($condition): ?>
    <p>Condition is true</p>
<?php elseif ($other): ?>
    <p>Other condition</p>
<?php else: ?>
    <p>Default</p>
<?php endif; ?>
```

### while

```php
$count = 0;
while ($count < 10) {
    echo $count;
    $count++;
}
```

### do-while

```php
$count = 0;
do {
    echo $count;
    $count++;
} while ($count < 10);
```

### for

```php
for ($i = 0; $i < 10; $i++) {
    echo $i;
}
```

### foreach

```php
// Basic
$fruits = ["Apple", "Banana", "Cherry"];
foreach ($fruits as $fruit) {
    echo $fruit;
}

// With key
$person = ["name" => "John", "age" => 30];
foreach ($person as $key => $value) {
    echo "$key: $value";
}

// By reference
foreach ($fruits as &$fruit) {
    $fruit = strtoupper($fruit);
}
unset($fruit); // Unset reference

// Using key => value in list
foreach ($data as ['name' => $name, 'age' => $age]) {
    echo "$name is $age years old";
}
```

### break & continue

```php
for ($i = 0; $i < 100; $i++) {
    if ($i == 5) break;      // Exit loop
    if ($i == 3) continue;   // Skip to next iteration
    echo $i;
}

// Breaking out of nested loops
outer:
for ($i = 0; $i < 10; $i++) {
    for ($j = 0; $j < 10; $j++) {
        if ($i * $j > 50) break outer;
    }
}
```

### switch

```php
switch ($day) {
    case "Monday":
        echo "Start of work week";
        break;
    case "Friday":
        echo "End of work week";
        break;
    case "Saturday":
    case "Sunday":
        echo "Weekend";
        break;
    default:
        echo "Midweek";
}
```

### match (PHP 8.0+)

```php
$statusCode = 200;

$result = match($statusCode) {
    200, 304 => "Success",
    404 => "Not Found",
    500 => "Server Error",
    default => throw new Exception("Unknown status code"),
};

// Strict comparison (no type juggling)
$result = match(true) {
    is_string($x) => "String: $x",
    is_int($x) => "Integer: $x",
    is_array($x) => "Array with " . count($x) . " elements",
};
```

### declare

```php
declare(strict_types=1);

// Ticks
declare(ticks=1);
register_tick_function(function() {
    echo "Tick\n";
});

// Encoding
declare(encoding='UTF-8');
```

### include/require

```php
// Include - generates a warning if file not found
include 'header.php';

// Require - generates a fatal error if file not found
require 'config.php';

// Include once - includes file only once
include_once 'helper.php';

// Require once - requires file only once
require_once 'database.php';
```

### goto

```php
goto loop;
// ... some code ...
loop:
echo "Jumped here";
```

---

## Functions

### User-Defined Functions

```php
// Basic function
function greet(string $name): string {
    return "Hello, $name!";
}

// Default parameters
function power($base, $exponent = 2) {
    return $base ** $exponent;
}

// Named arguments
$result = power(base: 2, exponent: 3); // 8

// Return type declaration
function add(int $a, int $b): int {
    return $a + $b;
}

// Void return type
function logMessage(string $message): void {
    echo $message;
}

// Nullable return type
function findUser(int $id): ?array {
    // returns array or null
}

// Union types (PHP 8.0+)
function process(int|float $value): string {
    return "Processing: $value";
}

// Intersection types (PHP 8.1+)
function getIterator(): Countable&Iterator {
    // ...
}
```

### Function Parameters

```php
// By value
function byValue($x) {
    $x = 10; // Only changes local copy
}

// By reference
function byReference(&$x) {
    $x = 10; // Changes original variable
}

// Variadic functions
function sum(...$numbers): int {
    return array_sum($numbers);
}

// Destructuring arguments
function process(string $name, int $age, string $city) {
    echo "$name, $age, from $city";
}

$person = ["Alice", 30, "NYC"];
process(...$person);

// Union types
function processValue(int|float|string $value) {
    return match(true) {
        is_int($value) => "Integer: $value",
        is_float($value) => "Float: $value",
        is_string($value) => "String: $value",
    };
}

// Intersection types (PHP 8.1+)
function processObject(Countable&Iterator $obj) {
    // ...
}
```

### Anonymous Functions (Closures)

```php
// Basic closure
$greet = function(string $name) {
    return "Hello, $name!";
};
echo $greet("World");

// Closure with use
$message = "Hello";
$greet = function(string $name) use ($message) {
    return "$message, $name!";
};

// By reference
$counter = 0;
$increment = function() use (&$counter) {
    $counter++;
};

// Closure binding
class Test {
    private $secret = "hidden";
}

$obj = new Test();
$closure = Closure::bind(function() {
    return $this->secret;
}, null, Test::class);

echo $closure($obj); // "hidden"

// Closure from function
function createMultiplier($factor) {
    return function($x) use ($factor) {
        return $x * $factor;
    };
}

$double = createMultiplier(2);
echo $double(5); // 10
```

### Arrow Functions (PHP 7.4+)

```php
// Single expression, implicit return
$square = fn($x) => $x * $x;
$add = fn($a, $b) => $a + $b;

// With type hints
$format = fn(string $name, int $age): string => "$name is $age";

// With use
$factor = 10;
$multiply = fn($x) => $x * $factor;

// In array_map
$numbers = [1, 2, 3, 4];
$doubled = array_map(fn($n) => $n * 2, $numbers);

// Closures can access outer scope automatically
$prefix = "Hello";
$greet = fn($name) => "$prefix, $name!";
```

### First Class Callable Syntax (PHP 8.1+)

```php
// Create callable from existing functions
strlenCallable = strlen(...);
$callable = array_map(...);

// Use in higher-order functions
$numbers = [1, 2, 3];
$result = array_map(strlen(...), ["hello", "world", "!"]);

// Partial application
function add(int $a, int $b): int {
    return $a + $b;
}
$addFive = add(..., 5); // Callable that adds 5
echo $addFive(3); // 8
```

---

## Classes and Objects

### Basic Syntax

```php
class Person {
    // Properties
    public string $name;
    protected int $age;
    private string $email;

    // Constructor
    public function __construct(string $name, int $age, string $email) {
        $this->name = $name;
        $this->age = $age;
        $this->email = $email;
    }

    // Method
    public function greet(): string {
        return "Hello, I'm {$this->name}";
    }

    // Static method
    public static function create(string $name): self {
        return new self($name, 0, "");
    }
}
```

### Visibility

```php
class Example {
    public $public;        // Accessible everywhere
    protected $protected;  // Accessible in class and subclasses
    private $private;      // Accessible only in this class

    public function test() {
        echo $this->public;
        echo $this->protected;
        echo $this->private;
    }
}

class Child extends Example {
    public function test() {
        echo $this->public;
        echo $this->protected;
        // echo $this->private; // Error!
    }
}

$obj = new Example();
echo $obj->public;
// echo $obj->protected; // Error!
// echo $obj->private;   // Error!
```

### Property Hooks (PHP 8.4+)

```php
class User {
    public string $name {
        get => $this->name;
        set(string $value) {
            $this->name = strtolower($value);
        }
    }

    public int $age {
        get => $this->age;
        set(int $value) {
            if ($value < 0) throw new ValueError("Age cannot be negative");
            $this->age = $value;
        }
    }
}

$user = new User();
$user->name = "JOHN";
echo $user->name; // "john"
```

### Inheritance

```php
class Animal {
    public string $name;

    public function __construct(string $name) {
        $this->name = $name;
    }

    public function speak(): string {
        return "...";
    }
}

class Dog extends Animal {
    public function speak(): string {
        return "Woof!";
    }

    public function fetch(string $item): string {
        return "{$this->name} fetches the $item";
    }
}

$dog = new Dog("Rex");
echo $dog->speak(); // "Woof!"
echo $dog->fetch("ball"); // "Rex fetches the ball"
```

### Abstract Classes

```php
abstract class Shape {
    abstract public function area(): float;
    abstract public function perimeter(): float;

    public function describe(): string {
        return "This shape has area: " . $this->area();
    }
}

class Circle extends Shape {
    public function __construct(private float $radius) {}

    public function area(): float {
        return M_PI * $this->radius ** 2;
    }

    public function perimeter(): float {
        return 2 * M_PI * $this->radius;
    }
}

class Rectangle extends Shape {
    public function __construct(
        private float $width,
        private float $height
    ) {}

    public function area(): float {
        return $this->width * $this->height;
    }

    public function perimeter(): float {
        return 2 * ($this->width + $this->height);
    }
}
```

### Interfaces

```php
interface Logger {
    public function log(string $message): void;
    public function getLogs(): array;
}

interface Cacheable {
    public function getCacheKey(): string;
    public function isExpired(): bool;
}

class FileLogger implements Logger, Cacheable {
    public function log(string $message): void {
        file_put_contents('log.txt', $message . "\n", FILE_APPEND);
    }

    public function getLogs(): array {
        return file('log.txt');
    }

    public function getCacheKey(): string {
        return 'file_logs';
    }

    public function isExpired(): bool {
        return false;
    }
}

// Interface for type checking
function process(Logger $logger) {
    $logger->log("Processing...");
}

// Nullable interface type
function processOptional(?Cacheable $cache) {
    if ($cache === null) {
        // Handle null
    }
}
```

### Traits

```php
trait LoggerTrait {
    public function log(string $message): void {
        echo date('Y-m-d H:i:s') . ": $message\n";
    }
}

trait CacheTrait {
    private array $cache = [];

    public function cache(string $key, mixed $value): void {
        $this->cache[$key] = $value;
    }

    public function getFromCache(string $key): mixed {
        return $this->cache[$key] ?? null;
    }
}

class UserService {
    use LoggerTrait, CacheTrait;

    public function getUser(int $id): ?array {
        $cacheKey = "user_$id";

        if ($cached = $this->getFromCache($cacheKey)) {
            $this->log("Cache hit for user $id");
            return $cached;
        }

        $this->log("Fetching user $id from database");
        $user = $this->fetchFromDb($id);
        $this->cache($cacheKey, $user);

        return $user;
    }
}

// Conflict resolution
trait A {
    public function method() { return "A"; }
}

trait B {
    public function method() { return "B"; }
}

class C {
    use A, B {
        B::method insteadof A;
        A::method as aliasMethod;
    }
}

// Modifying visibility
trait T {
    public function method() { return "T"; }
}

class D {
    use T {
        method as private;
    }
}
```

### Anonymous Classes

```php
$logger = new class {
    public function log(string $message): void {
        echo $message . "\n";
    }
};

// With constructor
$service = new class($db) {
    public function __construct(
        private \PDO $db
    ) {}

    public function query(string $sql): array {
        return $this->db->query($sql)->fetchAll();
    }
};

// Implementing interface
$handler = new class implements Logger {
    public function log(string $message): void {
        error_log($message);
    }
};
```

### Magic Methods

```php
class Magic {
    // Constructor
    public function __construct() {}

    // Destructor
    public function __destruct() {}

    // String conversion
    public function __toString(): string {
        return "Magic object";
    }

    // Called when method doesn't exist
    public function __call(string $method, array $args) {
        return "Called $method with " . implode(", ", $args);
    }

    // Called when static method doesn't exist
    public static function __callStatic(string $method, array $args) {
        return "Static call to $method";
    }

    // Property access when not accessible
    public function __get(string $name): mixed {
        return "Getting $name";
    }

    // Property set when not accessible
    public function __set(string $name, mixed $value): void {
        echo "Setting $name to $value";
    }

    // Property isset
    public function __isset(string $name): bool {
        return isset($this->$name);
    }

    // Property unset
    public function __unset(string $name): void {
        unset($this->$name);
    }

    // Serialization
    public function __serialize(): array {
        return ['data' => 'value'];
    }

    public function __unserialize(array $data): void {
        $this->data = $data['data'];
    }

    // Called before cloning
    public function __clone(): void {
        // Deep copy logic
    }

    // Serialization (old interface)
    public function __sleep(): array {
        return ['data'];
    }

    public function __wakeup(): void {
        // Reconstruction logic
    }

    // Called when invoked as function
    public function __invoke(string $arg): string {
        return "Called with $arg";
    }

    // Called when counting
    public function count(): int {
        return 42;
    }

    // Called when iterating
    public function getIterator(): Traversable {
        return new ArrayIterator([]);
    }

    // Called when string offset access
    public function offsetExists(mixed $offset): bool {}
    public function offsetGet(mixed $offset): mixed {}
    public function offsetSet(mixed $offset, mixed $value): void {}
    public function offsetUnset(mixed $offset): void {}

    // Debug information
    public function __debugInfo(): array {
        return ['custom' => 'info'];
    }
}
```

### Object Cloning

```php
class Address {
    public function __construct(
        public string $street,
        public string $city
    ) {}
}

class Person {
    public Address $address;

    public function __construct(string $street, string $city) {
        $this->address = new Address($street, $city);
    }

    // Shallow copy (default)
    // public function __clone() {}

    // Deep copy
    public function __clone() {
        $this->address = clone $this->address;
    }
}

$person1 = new Person("123 Main St", "NYC");
$person2 = clone $person1;

// Modify clone without affecting original
$person2->address->city = "LA";
echo $person1->address->city; // "NYC"
echo $person2->address->city; // "LA"
```

### Late Static Bindings

```php
class Base {
    public static function who(): string {
        return static::class; // Late static binding
    }
}

class Child extends Base {
    public static function who(): string {
        return static::class;
    }
}

echo Base::who();  // "Base"
echo Child::who(); // "Child"

// __CLASS__ vs static::class
class ParentClass {
    public static function test() {
        return [__CLASS__, static::class];
    }
}

class ChildClass extends ParentClass {
    // ...
}

// __CLASS__ always returns the class where defined
// static::class returns the class where called from
```

### Covariance and Contravariance (PHP 7.4+)

```php
// Covariance: Return types can be more specific in child
class Animal {}
class Dog extends Animal {}

class Factory {
    public function create(): Animal {
        return new Animal();
    }
}

class DogFactory extends Factory {
    // Covariant return type
    public function create(): Dog {
        return new Dog();
    }
}

// Contravariance: Parameter types can be more general in child
class Processor {
    public function process(Animal $animal): string {
        return "Processing animal";
    }
}

class DogProcessor extends Processor {
    // Contravariant parameter type
    public function process(Dog $animal): string { // Error in PHP
        return "Processing dog";
    }
}

// PHP 8.0+ allows contravariance
class Processor2 {
    public function process(object $obj): string {
        return "Processing object";
    }
}

class DogProcessor2 extends Processor2 {
    // More specific parameter type
    public function process(Dog $animal): string { // Allowed
        return "Processing dog";
    }
}
```

---

## Namespaces

### Defining Namespaces

```php
// File: src/App/Models/User.php
namespace App\Models;

class User {
    public function __construct(
        private string $name,
        private string $email
    ) {}
}

// File: src/App/Services/UserService.php
namespace App\Services;

use App\Models\User;

class UserService {
    public function createUser(string $name, string $email): User {
        return new User($name, $email);
    }
}
```

### Sub-namespaces

```php
namespace App\Models\Database;

class Connection {
    // ...
}

namespace App\Models\Database\MySQL;

class MySQLConnection extends \App\Models\Database\Connection {
    // ...
}
```

### Multiple Namespaces in Same File

```php
namespace App\Models {
    class User {}
    class Post {}
}

namespace App\Services {
    use App\Models\User;
    class UserService {}
}
```

### Aliasing and Importing

```php
// Import a class
use App\Models\User;

// Import with alias
use App\Models\User as UserModel;

// Import a function
use function App\Helpers\formatDate;

// Import a constant
use const App\Config\MAX_USERS;

// Group use declarations
use App\Models\{User, Post, Comment};
use App\Services\{UserService, PostService};

// Import with sub-namespace
use App\Models\Database\MySQL\MySQLConnection;
// or
use App\Models\Database\MySQL\{MySQLConnection};
```

### Fallback to Global Space

```php
namespace App\Models;

use function strlen; // Import global function

class Example {
    public function test(): void {
        // Call global function without namespace
        $len = \strlen("hello"); // Full qualified

        // Or use the imported function
        $len = strlen("hello"); // Imported

        // Global constant
        $pi = \M_PI;
    }
}
```

### Name Resolution Rules

```
1. Fully qualified name: starts with \
   Example: \App\Models\User

2. Qualified name: starts with namespace prefix
   Example: Models\User (resolved based on current namespace)

3. Unqualified name: no namespace prefix
   Example: User (resolved based on imports or current namespace)
```

---

## Enumerations (PHP 8.1+)

### Basic Enums

```php
enum Suit {
    case Hearts;
    case Diamonds;
    case Clubs;
    case Spades;
}

$suit = Suit::Hearts;

match ($suit) {
    Suit::Hearts => "Hearts",
    Suit::Diamonds => "Diamonds",
    Suit::Clubs => "Clubs",
    Suit::Spades => "Spades",
};
```

### Backed Enums

```php
enum Color: string {
    case Red = "red";
    case Green = "green";
    case Blue = "blue";
}

// Get value
echo Color::Red->value; // "red"

// Get name
echo Color::Red->name; // "Red"

// Create from value
$color = Color::from("blue"); // Color::Blue

// Try from value (returns null if not found)
$color = Color::tryFrom("yellow"); // null
```

### Enum Methods

```php
enum Status: int {
    case Pending = 0;
    case Active = 1;
    case Inactive = 2;

    public function label(): string {
        return match($this) {
            self::Pending => "Pending",
            self::Active => "Active",
            self::Inactive => "Inactive",
        };
    }

    public function isActive(): bool {
        return $this === self::Active;
    }

    public static function activeCases(): array {
        return array_filter(
            self::cases(),
            fn($case) => $case->isActive()
        );
    }
}

echo Status::Active->label(); // "Active"

// Get all cases
$allCases = Status::cases();
```

### Enum with Interface

```php
interface HasLabel {
    public function label(): string;
}

enum Permission: string implements HasLabel {
    case Read = "read";
    case Write = "write";
    case Execute = "execute";

    public function label(): string {
        return ucfirst($this->value);
    }
}
```

### Enum Constants

```php
enum Planet {
    case Mercury;
    case Venus;
    case Earth;

    const EARTH_INDEX = 2;
}

echo Planet::EARTH_INDEX; // 2
```

---

## Errors & Exceptions

### Error Handling (PHP 7+)

```php
// Error hierarchy
// Throwable
//   ├── Exception
//   │     ├── RuntimeException
//   │     │     ├── InvalidArgumentException
//   │     │     ├── OutOfRangeException
//   │     │     ├── LogicException
//   │     │     └── ...
//   │     └── ...
//   └── Error
//         ├── TypeError
//         ├── ValueError
//         ├── ArithmeticError
//         ├── DivisionByZeroError
//         └── ...

// Try-catch-finally
try {
    $result = 10 / 0;
} catch (DivisionByZeroError $e) {
    echo "Division by zero: " . $e->getMessage();
} catch (Throwable $e) {
    echo "Error: " . $e->getMessage();
} finally {
    echo "Cleanup code runs always";
}

// Custom exceptions
class ValidationException extends \Exception {
    public function __construct(
        private array $errors,
        int $code = 0,
        ?\Throwable $previous = null
    ) {
        parent::__construct(
            "Validation failed",
            $code,
            $previous
        );
    }

    public function getErrors(): array {
        return $this->errors;
    }
}

// Throwing exceptions
throw new ValidationException([
    'email' => 'Invalid email format',
    'name' => 'Name is required'
]);
```

### Extending Exceptions

```php
class DatabaseException extends \RuntimeException {
    public function __construct(
        string $query,
        ?\Throwable $previous = null
    ) {
        parent::__construct(
            "Database query failed: $query",
            0,
            $previous
        );
    }
}

class ConnectionException extends DatabaseException {
    // Inherits from DatabaseException
}

// Using
try {
    $db->query("SELECT * FROM users");
} catch (ConnectionException $e) {
    echo "Connection failed";
} catch (DatabaseException $e) {
    echo "Query failed";
}
```

### Fibers (PHP 8.1+)

```php
$fiber = new Fiber(function (): void {
    echo "Fiber started\n";
    $value = Fiber::suspend("suspend value");
    echo "Fiber resumed with: $value\n";
});

// Start the fiber
$result = $fiber->start(); // "Fiber started"
// $result = "suspend value" (value passed to suspend)

// Resume the fiber
$fiber->resume("resume value"); // "Fiber resumed with: resume value"

// Check fiber state
$fiber->isStarted();   // true
$fiber->isSuspended(); // false
$fiber->isTerminated(); // false
$fiber->isRunning();   // false

// Get return value
$returnValue = $fiber->getReturn();
```

### Generators

```php
// Basic generator
function fibonacci(): Generator {
    $a = 0;
    $b = 1;

    while (true) {
        yield $a;
        [$a, $b] = [$b, $a + $b];
    }
}

// Using generator
foreach (fibonacci() as $num) {
    echo $num . "\n";
    if ($num > 100) break;
}

// Generator with send
function multiplier($factor): Generator {
    while (true) {
        $number = yield $factor;
        if ($number === null) break;
        yield $number * $factor;
    }
}

$gen = multiplier(2);
$gen->current();  // Start generator
$gen->send(5);    // Returns 10
$gen->send(10);   // Returns 20

// Generator with return value
function results(): Generator {
    yield 1;
    yield 2;
    yield 3;
    return "done"; // Accessible via getReturn()
}

$gen = results();
foreach ($gen as $value) {
    echo $value;
}
echo $gen->getReturn(); // "done"
```

---

## Attributes (PHP 8.0+)

### Basic Usage

```php
#[Attribute]
class Route {
    public function __construct(
        public string $method,
        public string $path
    ) {}
}

#[Route("GET", "/users")]
class UserController {
    #[Route("GET", "/users/{id}")]
    public function show(int $id): Response {
        // ...
    }

    #[Route("POST", "/users")]
    public function store(Request $request): Response {
        // ...
    }
}

// Reading attributes
$refClass = new ReflectionClass(UserController::class);

foreach ($refClass->getMethods() as $method) {
    $attrs = $method->getAttributes(Route::class);

    foreach ($attrs as $attr) {
        $route = $attr->newInstance();
        echo "Route: {$route->method} {$route->path}\n";
    }
}
```

### Attribute Targets

```php
#[Attribute(Attribute::TARGET_CLASS | Attribute::TARGET_METHOD)]
class MyAttribute {
    // Can be applied to classes and methods
}

#[Attribute(Attribute::TARGET_PROPERTY)]
class Validate {
    public function __construct(
        public string $rule
    ) {}
}

class User {
    #[Validate(rule: "required")]
    public string $name;

    #[Validate(rule: "email")]
    public string $email;
}
```

### Attribute Flags

```php
#[Attribute(Attribute::IS_REPEATABLE)]
class Middleware {
    public function __construct(
        public string $name
    ) {}
}

// Can be applied multiple times
#[Middleware("auth")]
#[Middleware("rate-limit")]
#[Middleware("log")]
class MyController {}
```

### Predefined Attributes

```php
// #[Override]
class ParentClass {
    public function method(): string { return "parent"; }
}

class ChildClass extends ParentClass {
    #[Override]
    public function method(): string { return "child"; }
    // Error if method doesn't exist in parent
}

// #[Deprecated]
class OldClass {
    #[Deprecated(message: "Use NewClass instead")]
    public function oldMethod(): void {}
}

// #[AllowDynamicProperties]
#[AllowDynamicProperties]
class DynamicClass {
    // Can add properties dynamically
}

// #[SensitiveParameter]
class User {
    public function __construct(
        #[SensitiveParameter]
        private string $password
    ) {}
    // Password won't appear in stack traces
}

// #[NoDiscard]
#[NoDiscard("Return value should be used")]
function importantFunction(): string {
    return "result";
}
```

---

## Predefined Variables (Superglobals)

### $GLOBALS

```php
// References all variables in global scope
$GLOBALS['myVar'] = "Hello";
function test() {
    echo $GLOBALS['myVar']; // "Hello"
}
```

### $_SERVER

```php
$_SERVER['HTTP_HOST'];       // Host header
$_SERVER['REQUEST_URI'];     // Request URI
$_SERVER['REQUEST_METHOD'];  // GET, POST, etc.
$_SERVER['REMOTE_ADDR'];     // Client IP
$_SERVER['HTTP_USER_AGENT']; // Browser user agent
$_SERVER['HTTPS'];           // "on" if HTTPS
$_SERVER['SERVER_NAME'];     // Server hostname
$_SERVER['SERVER_PORT'];     // Server port
$_SERVER['SCRIPT_FILENAME']; // Script file path
$_SERVER['QUERY_STRING'];    // URL query string
$_SERVER['HTTP_REFERER'];    // Referrer URL
$_SERVER['HTTP_ACCEPT_LANGUAGE']; // Client languages
```

### $_GET & $_POST

```php
// URL: ?name=John&age=30
$name = $_GET['name']; // "John"
$age = $_GET['age'];   // 30

// Form POST data
$email = $_POST['email'];
$password = $_POST['password'];
```

### $_FILES

```php
if ($_SERVER['REQUEST_METHOD'] === 'POST') {
    $file = $_FILES['upload'];

    $name = $file['name'];
    $type = $file['type'];
    $tmpName = $file['tmp_name'];
    $error = $file['error'];
    $size = $file['size'];

    if ($error === UPLOAD_ERR_OK) {
        move_uploaded_file($tmpName, "uploads/$name");
    }
}
```

### $_SESSION

```php
session_start();

// Set session variable
$_SESSION['user_id'] = 123;
$_SESSION['username'] = "john";

// Get session variable
$userId = $_SESSION['user_id'] ?? null;

// Destroy session
session_unset();
session_destroy();
```

### $_COOKIE

```php
// Set cookie
setcookie("preferences", "dark", time() + 86400 * 30);

// Read cookie
$preferences = $_COOKIE['preferences'] ?? null;

// Delete cookie
setcookie("preferences", "", time() - 3600);
```

### $_ENV & $php_errormsg

```php
// Environment variables
$dbHost = $_ENV['DB_HOST'] ?? 'localhost';

// Previous error message (when track_errors is on)
if (isset($php_errormsg)) {
    echo "Previous error: $php_errormsg";
}
```

### $argc & $argv

```php
// Command line: php script.php arg1 arg2
echo $argc;   // 3 (script name + 2 args)
echo $argv[0]; // "script.php"
echo $argv[1]; // "arg1"
echo $argv[2]; // "arg2"
```

---

## Predefined Interfaces & Classes

### Iterator Interface

```php
class NumberCollection implements Iterator {
    private array $numbers;
    private int $position = 0;

    public function __construct(array $numbers) {
        $this->numbers = $numbers;
    }

    public function current(): mixed {
        return $this->numbers[$this->position];
    }

    public function key(): mixed {
        return $this->position;
    }

    public function next(): void {
        $this->position++;
    }

    public function rewind(): void {
        $this->position = 0;
    }

    public function valid(): bool {
        return isset($this->numbers[$this->position]);
    }
}

$collection = new NumberCollection([1, 2, 3]);
foreach ($collection as $num) {
    echo $num;
}
```

### Countable Interface

```php
class MyCollection implements Countable {
    private array $items = [];

    public function add(mixed $item): void {
        $this->items[] = $item;
    }

    public function count(): int {
        return count($this->items);
    }
}

$collection = new MyCollection();
$collection->add("a");
$collection->add("b");
echo count($collection); // 2
```

### ArrayAccess Interface

```php
class Config implements ArrayAccess {
    private array $data = [];

    public function offsetExists(mixed $offset): bool {
        return isset($this->data[$offset]);
    }

    public function offsetGet(mixed $offset): mixed {
        return $this->data[$offset] ?? null;
    }

    public function offsetSet(mixed $offset, mixed $value): void {
        $this->data[$offset] = $value;
    }

    public function offsetUnset(mixed $offset): void {
        unset($this->data[$offset]);
    }
}

$config = new Config();
$config['database'] = 'mysql';
echo $config['database']; // "mysql"
isset($config['database']); // true
unset($config['database']);
```

### Closure Class

```php
$closure = function($x) { return $x * 2; };

// Closure methods
$reflection = new ReflectionFunction($closure);
$reflection->getClosure(); // Get the closure
$reflection->getParameters(); // Get parameters
$reflection->getDocComment(); // Get doc comment

// Closure::bind
class Secret {
    private $password = "hidden";
}

$closure = Closure::bind(
    fn(Secret $s) => $s->password,
    null,
    Secret::class
);

$secret = new Secret();
echo $closure($secret); // "hidden"
```

### Throwable Interface

```php
// All exceptions and errors implement Throwable
try {
    throw new RuntimeException("Error");
} catch (Throwable $e) {
    echo $e->getMessage();    // "Error"
    echo $e->getCode();       // 0
    echo $e->getFile();       // File path
    echo $e->getLine();       // Line number
    echo $e->getTraceAsString(); // Stack trace string
    echo $e->getPrevious();   // Previous exception (if any)
    echo $e->getTrace();      // Stack trace array
}
```

### WeakReference & WeakMap (PHP 8.0+)

```php
// WeakReference
$obj = new stdClass;
$ref = WeakReference::create($obj);

echo $ref->get(); // stdClass object

unset($obj);
echo $ref->get(); // null

// WeakMap
class User {
    public string $name;
    public function __construct(string $name) {
        $this->name = $name;
    }
}

$cache = new WeakMap();

$user = new User("Alice");
$cache[$user] = ["last_login" => time()];

echo $cache[$user]["last_login"];

unset($user); // Object garbage collected
// Entry automatically removed from WeakMap
```

---

## Quick Reference

### Type Casting

```php
(int) $var;       // Cast to integer
(float) $var;     // Cast to float
(string) $var;    // Cast to string
(bool) $var;      // Cast to boolean
(array) $var;     // Cast to array
(object) $var;    // Cast to object
unset($var);      // Unset variable

// Type checking functions
is_int($var);
is_float($var);
is_string($var);
is_bool($var);
is_array($var);
is_object($var);
is_null($var);
is_resource($var);
is_callable($var);
is_numeric($var);
```

### String Functions Quick Reference

```php
strlen()           // String length
strpos()           // Find position of first occurrence
strrpos()          // Find position of last occurrence
substr()           // Return portion of string
str_replace()      // Replace all occurrences
strtoupper()       // Make string uppercase
strtolower()       // Make string lowercase
ucfirst()          // Make first character uppercase
lcfirst()          // Make first character lowercase
ucwords()          // Uppercase first character of each word
trim()             // Strip whitespace from both sides
ltrim()            // Strip whitespace from left side
rtrim()            // Strip whitespace from right side
explode()          // Split string by separator
implode()          // Join array elements
str_contains()     // Check if string contains substring
str_starts_with()  // Check if string starts with substring
str_ends_with()    // Check if string ends with substring
sprintf()          // Return formatted string
number_format()    // Format number with commas and decimals
nl2br()            // Insert HTML line breaks
htmlspecialchars() // Convert special chars to HTML entities
html_entity_decode() // Convert HTML entities back
mb_strlen()        // Multibyte string length
mb_strpos()        // Multibyte string position
mb_substr()        // Multibyte substring
```

### Array Functions Quick Reference

```php
count()            // Count elements
array_push()       // Push element to end
array_pop()        // Pop element from end
array_shift()      // Remove first element
array_unshift()    // Add element to beginning
array_merge()      // Merge arrays
array_combine()    // Create array from keys and values
array_keys()       // Get array keys
array_values()     // Get array values
array_flip()       // Flip keys and values
array_reverse()    // Reverse array
array_slice()      // Extract portion
array_splice()     // Remove/replace portion
array_map()        // Apply callback to elements
array_filter()     // Filter elements
array_reduce()     // Reduce to single value
array_walk()       // Apply callback to each element
sort()             // Sort array
rsort()            // Sort array in reverse
asort()            // Sort maintaining key association
arsort()           // Sort in reverse maintaining key association
ksort()            // Sort by key
krsort()           // Sort by key in reverse
usort()            // Sort with custom comparison
in_array()         // Check if value exists
array_search()     // Search for value
array_key_exists() // Check if key exists
array_unique()     // Remove duplicates
array_diff()       // Difference between arrays
array_intersect()  // Intersection of arrays
array_chunk()      // Split into chunks
array_column()     // Extract column
array_pad()        // Pad array to length
array_fill()       // Fill array with value
range()            // Create array of range
compact()          // Create array from variables
extract()          // Import variables from array
```

---

## Resources

- **Official PHP Documentation**: https://www.php.net/manual/en/
- **PHP: The Right Way**: https://phptherightway.com
- **PHP-FIG (Framework Interop Group)**: https://www.php-fig.org
- **Composer**: https://getcomposer.org
- **Packagist**: https://packagist.org

---

*Document generated from PHP 8.5 documentation (September 2026)*
