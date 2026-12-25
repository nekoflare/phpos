<?php

function add(int $a, int $b): int {
    return $a + $b;
}

function multiply(int $a, int $b): int {
    return $a * $b;
}

function square(int $x): int {
    return $x * $x;
}

function my_abs(int $x): int {
    if ($x < 0) {
        return -$x;
    }
    return $x;
}

function max_val(int $a, int $b): int {
    if ($a > $b) {
        return $a;
    }
    return $b;
}

function sign(int $x): int {
    if ($x < 0) {
        return -1;
    }
    if ($x > 0) {
        return 1;
    }
    return 0;
}

function classify(int $x): int {
    if ($x < 0) {
        if ($x < -100) {
            return -3;
        }
        if ($x < -10) {
            return -2;
        }
        return -1;
    }
    if ($x > 100) {
        return 3;
    }
    if ($x > 10) {
        return 2;
    }
    return 1;
}

function factorial(int $n): int {
    if ($n <= 1) {
        return 1;
    }
    return $n * factorial($n - 1);
}

function fib(int $n): int {
    if ($n <= 1) {
        return $n;
    }
    return fib($n - 1) + fib($n - 2);
}

function gcd(int $a, int $b): int {
    if ($b == 0) {
        return $a;
    }
    return gcd($b, $a % $b);
}

function power(int $base, int $exp): int {
    if ($exp <= 0) {
        return 1;
    }
    return $base * power($base, $exp - 1);
}

function is_even(int $n): int {
    if ($n == 0) {
        return 1;
    }
    if ($n == 1) {
        return 0;
    }
    return is_even($n - 2);
}

function sum_squares(int $a, int $b): int {
    return square($a) + square($b);
}

function collatz(int $n): int {
    if ($n == 1) {
        return 0;
    }
    if ($n % 2 == 0) {
        return collatz($n / 2) + 1;
    }
    return collatz($n * 3 + 1) + 1;
}

function sum_to(int $n): int {
    $sum = 0;
    $i = 1;
    while ($i <= $n) {
        $sum = $sum + $i;
        $i = $i + 1;
    }
    return $sum;
}

function collatz_steps(int $n): int {
    $steps = 0;
    while ($n != 1) {
        if ($n % 2 == 0) {
            $n = $n / 2;
        } else {
            $n = $n * 3 + 1;
        }
        $steps = $steps + 1;
    }
    return $steps;
}

function factorial_for(int $n): int {
    $result = 1;
    for ($i = 2; $i <= $n; $i = $i + 1) {
        $result = $result * $i;
    }
    return $result;
}

function sum_of_squares(int $n): int {
    $sum = 0;
    for ($i = 1; $i <= $n; $i = $i + 1) {
        $sum = $sum + $i * $i;
    }
    return $sum;
}

function find_first_even(int $n): int {
    for ($i = 1; $i <= $n; $i = $i + 1) {
        if ($i % 2 == 0) {
            break;
        }
    }
    return $i;
}

function count_odds(int $n): int {
    $count = 0;
    for ($i = 1; $i <= $n; $i = $i + 1) {
        if ($i % 2 == 0) {
            continue;
        }
        $count = $count + 1;
    }
    return $count;
}

function sum_until(int $limit): int {
    $sum = 0;
    for ($i = 1; ; $i = $i + 1) {
        $sum = $sum + $i;
        if ($sum > $limit) {
            break;
        }
    }
    return $i - 1;
}


function day_type(int $day): int {
    switch ($day) {
        case 1:
            echo 10;
        case 2:
            echo 20;
        case 3:
            echo 30;
        default:
            echo 99;
    }
    return 0;
}

function classify_switch(int $x): int {
    $result = 0;
    switch ($x) {
        case -1:
            $result = 100;
        case 0:
            $result = 200;
        case 1:
            $result = 300;
        default:
            $result = 400;
    }
    return $result;
}

function grade_match(int $score): int {
    return match ($score) {
        100 => 4,
        90 => 3,
        80 => 2,
        default => 1,
    };
}

function string_demo(): int {
    echo strlen("hello");
    echo strlen("");

    $a = "hello";
    $b = "world";
    $greeting = $a . " " . $b;
    echo $greeting;
    echo strlen($greeting);

    if ("abc" == "abc") {
        echo 1;
    }
    if ("abc" != "xyz") {
        echo 2;
    }
    if ($a == $b) {
        echo 99;
    }
    if ($a != $b) {
        echo 3;
    }
    return 0;
}

class Point {
    public int $x;
    public int $y;
}

interface Shape {
    public function area(): int;
}

enum Color {
    case Red;
    case Green;
    case Blue;
}

echo factorial(3);
echo fib(5);
echo gcd(12, 8);
echo power(2, 3);
echo classify(7);
echo sign(0);
echo max_val(42, 17);
echo my_abs(-99);
echo sum_squares(3, 4);
echo collatz(16);
echo is_even(42);
echo square(12);
echo sum_to(100);
echo collatz_steps(1000000);
echo factorial_for(10);
echo sum_of_squares(10);
echo "hello world";
echo "aPHP AOT compiler";
echo find_first_even(20);
echo count_odds(20);
echo sum_until(100);
echo string_demo();
echo day_type(1);
echo day_type(2);
echo day_type(3);
echo day_type(7);
echo classify_switch(-1);
echo classify_switch(0);
echo classify_switch(5);
echo grade_match(100);
echo grade_match(90);
echo grade_match(50);

function array_literal_demo(): int {
    $arr = [10, 20, 30];
    echo $arr[0];
    echo $arr[1];
    echo $arr[2];
    return 0;
}

function array_build_demo(): int {
    $arr = [];
    for ($i = 0; $i < 5; $i = $i + 1) {
        $arr[$i] = $i * $i;
    }
    echo $arr[0];
    echo $arr[4];
    return 0;
}

function array_foreach_sum(int $n): int {
    $arr = [];
    for ($i = 0; $i < $n; $i = $i + 1) {
        $arr[$i] = $i + 1;
    }
    $sum = 0;
    foreach ($arr as $val) {
        $sum = $sum + $val;
    }
    return $sum;
}

function array_foreach_product(): int {
    $arr = [2, 3, 4, 5];
    $product = 1;
    foreach ($arr as $val) {
        $product = $product * $val;
    }
    return $product;
}

echo array_literal_demo();
echo array_build_demo();
echo array_foreach_sum(5);
echo array_foreach_sum(10);
echo array_foreach_product();

class Vector {
    public int $x;
    public int $y;

    public function __construct(int $x, int $y) {
        $this->x = $x;
        $this->y = $y;
    }

    public function getX(): int {
        return $this->x;
    }

    public function getY(): int {
        return $this->y;
    }

    public function manhattan(): int {
        return $this->x + $this->y;
    }
}

function vector_sum(): int {
    $a = new Vector(3, 4);
    $b = new Vector(10, 20);
    return $a->manhattan() + $b->manhattan();
}

echo vector_sum();

// === Inheritance demo ===

class Animal {
    public int $age;

    public function __construct(int $age) {
        $this->age = $age;
    }

    public function getAge(): int {
        return $this->age;
    }

    public function describe(): int {
        return $this->age;
    }
}

class Dog extends Animal {
    public int $tricks;

    public function __construct(int $age, int $tricks) {
        parent::__construct($age);
        $this->tricks = $tricks;
    }

    public function getTricks(): int {
        return $this->tricks;
    }

    public function describe(): int {
        return $this->age + $this->tricks;
    }
}

class Puppy extends Dog {
    public function __construct(int $age, int $tricks) {
        parent::__construct($age, $tricks);
    }

    public function describe(): int {
        return $this->age * $this->tricks;
    }
}

$animal = new Animal(10);
echo $animal->getAge();
echo $animal->describe();

$dog = new Dog(5, 12);
echo $dog->getAge();
echo $dog->getTricks();
echo $dog->describe();

$puppy = new Puppy(2, 8);
echo $puppy->getAge();
echo $puppy->getTricks();
echo $puppy->describe();

// === Interface demo ===

interface Printable {
    public function toString(): int;
}

class Item implements Printable {
    public int $id;

    public function __construct(int $id) {
        $this->id = $id;
    }

    public function toString(): int {
        return $this->id;
    }
}

$item = new Item(42);
echo $item->toString();

// === Trait demo ===

trait Loggable {
    public function log(): int {
        return $this->id;
    }
}

class Entity {
    public int $id;

    public function __construct(int $id) {
        $this->id = $id;
    }
}

class AuditLog extends Entity {
    use Loggable;

    public function __construct(int $id) {
        parent::__construct($id);
    }
}

$audit = new AuditLog(99);
echo $audit->log();

// === Abstract class demo ===

abstract class GeometricShape {
    public int $sides;

    abstract public function area(): int;

    public function describe(): int {
        return $this->sides;
    }
}

class Circle extends GeometricShape {
    public int $radius;

    public function __construct(int $r) {
        $this->radius = $r;
        $this->sides = 0;
    }

    public function area(): int {
        return $this->radius * $this->radius;
    }
}

class Rect extends GeometricShape {
    public int $w;
    public int $h;

    public function __construct(int $w, int $h) {
        $this->w = $w;
        $this->h = $h;
        $this->sides = 4;
    }

    public function area(): int {
        return $this->w * $this->h;
    }
}

$circle = new Circle(7);
echo $circle->area();
echo $circle->describe();

$rect = new Rect(3, 5);
echo $rect->area();
echo $rect->describe();

// === Static methods & properties demo ===

class MathUtils {
    public static int $counter = 0;

    public static function add(int $a, int $b): int {
        return $a + $b;
    }

    public static function multiply(int $a, int $b): int {
        return $a * $b;
    }

    public static function increment(): int {
        self::$counter = self::$counter + 1;
        return self::$counter;
    }
}

echo MathUtils::add(100, 200);
echo MathUtils::multiply(6, 7);
echo MathUtils::increment();
echo MathUtils::increment();
echo MathUtils::increment();
echo MathUtils::$counter;
