<?php
// String benchmark — runs on both aPHP and PHP 8.5

function concat_bench(int $n): int {
    $s = "";
    for ($i = 0; $i < $n; $i = $i + 1) {
        $s = $s . "x";
    }
    return $n;
}

function build_string(int $n): int {
    $s = "hello";
    for ($i = 0; $i < $n; $i = $i + 1) {
        $s = $s . " world";
    }
    return $n;
}

echo concat_bench(10000);
echo build_string(10000);
