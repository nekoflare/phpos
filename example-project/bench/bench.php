<?php
// ─── aPHP Benchmark ─────────────────────────────────────────────
// Single file, works for both aPHP (native) and PHP (ZendVM).

function fib(int $n): int {
    if ($n <= 1) { return $n; }
    return fib($n - 1) + fib($n - 2);
}

function ackermann(int $m, int $n): int {
    if ($m == 0) { return $n + 1; }
    if ($n == 0) { return ackermann($m - 1, 1); }
    return ackermann($m - 1, ackermann($m, $n - 1));
}

function collatz_steps(int $n): int {
    if ($n == 1) { return 0; }
    if ($n % 2 == 0) { return collatz_steps($n / 2) + 1; }
    return collatz_steps($n * 3 + 1) + 1;
}

function tree_sum(int $n): int {
    if ($n <= 0) { return 1; }
    return tree_sum($n - 1) + tree_sum($n - 2);
}

function hanoi(int $n, int $from, int $to, int $aux): int {
    if ($n == 1) { return 1; }
    return hanoi($n - 1, $from, $aux, $to) + hanoi($n - 1, $aux, $to, $from) + 1;
}

function main(): int {
    echo fib(38);
    echo ackermann(3, 11);
    echo hanoi(25, 1, 3, 2);
    echo tree_sum(30);
    echo collatz_steps(1000000);
    return 0;
}

main();
