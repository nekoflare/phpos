#!/usr/bin/env bash
set -euo pipefail

APHP="../../compiler/target/debug/aphp"
ROUNDS=3

echo "╔══════════════════════════════════════════════════════════════╗"
echo "║                aPHP Benchmark Suite                          ║"
echo "╚══════════════════════════════════════════════════════════════╝"
echo ""

echo "Compiling bench.php with aPHP (-O3, safe/PIE)..."
$APHP compile bench.php -o bench -O 3 2>/dev/null

echo "Compiling bench.php with aPHP (-O3, --danger/no-PIE)..."
$APHP compile bench.php -o bench_danger -O 3 --danger 2>/dev/null
echo ""

echo "  Benchmarks:"
echo "    fib(38)          — recursive fibonacci"
echo "    ackermann(3,11)  — deep nested recursion"
echo "    hanoi(25)        — towers of hanoi move count"
echo "    tree_sum(30)     — binary tree sum"
echo "    collatz(1M)      — collatz chain length"
echo ""

echo "Running aPHP native, safe (-O3, PIE/ASLR on) x${ROUNDS}..."
TOTAL=0
for i in $(seq 1 $ROUNDS); do
    t=$( { time ./bench; } 2>&1 | grep real | awk '{print $2}')
    MS=$(echo "$t" | sed 's/0m//' | sed 's/s//' | tr ',' '.' | awk '{printf "%.0f", $1 * 1000}')
    echo "    Run $i: ${MS}ms"
    TOTAL=$((TOTAL + MS))
done
APH_P_AVG=$((TOTAL / ROUNDS))
echo "    Average: ${APH_P_AVG}ms"
echo ""

echo "Running aPHP native, --danger (-O3, no-PIE/ASLR off) x${ROUNDS}..."
TOTAL=0
for i in $(seq 1 $ROUNDS); do
    t=$( { time ./bench_danger; } 2>&1 | grep real | awk '{print $2}')
    MS=$(echo "$t" | sed 's/0m//' | sed 's/s//' | tr ',' '.' | awk '{printf "%.0f", $1 * 1000}')
    echo "    Run $i: ${MS}ms"
    TOTAL=$((TOTAL + MS))
done
DANGER_AVG=$((TOTAL / ROUNDS))
echo "    Average: ${DANGER_AVG}ms"
echo ""

if command -v php &>/dev/null; then
    PHP_VER=$(php -r 'echo PHP_VERSION;')
    echo "Running PHP $PHP_VER (ZendVM) x${ROUNDS}..."
    TOTAL=0
    for i in $(seq 1 $ROUNDS); do
        t=$( { time php bench.php; } 2>&1 | grep real | awk '{print $2}')
        MS=$(echo "$t" | sed 's/0m//' | sed 's/s//' | tr ',' '.' | awk '{printf "%.0f", $1 * 1000}')
        echo "    Run $i: ${MS}ms"
        TOTAL=$((TOTAL + MS))
    done
    PHP_AVG=$((TOTAL / ROUNDS))
    echo "    Average: ${PHP_AVG}ms"
    echo ""

    echo "════════════════════════════════════════════════════════════════"
    printf "  %-30s %8d ms\n" "aPHP native, safe (PIE)" "$APH_P_AVG"
    printf "  %-30s %8d ms\n" "aPHP native, --danger (no-PIE)" "$DANGER_AVG"
    printf "  %-30s %8d ms\n" "PHP $PHP_VER (ZendVM)" "$PHP_AVG"
    echo ""
    RATIO=$(awk "BEGIN {printf \"%.1f\", $PHP_AVG / $APH_P_AVG}")
    DANGER_RATIO=$(awk "BEGIN {printf \"%.1f\", $PHP_AVG / $DANGER_AVG}")
    DANGER_DELTA=$(awk "BEGIN {printf \"%.1f\", ($APH_P_AVG - $DANGER_AVG) * 100 / $APH_P_AVG}")
    echo "  → aPHP (safe) is ${RATIO}x faster than PHP"
    echo "  → aPHP (--danger) is ${DANGER_RATIO}x faster than PHP (${DANGER_DELTA}% vs safe)"
    echo "════════════════════════════════════════════════════════════════"
else
    echo "════════════════════════════════════════════════════════════════"
    printf "  %-30s %8d ms\n" "aPHP native, safe (PIE)" "$APH_P_AVG"
    printf "  %-30s %8d ms\n" "aPHP native, --danger (no-PIE)" "$DANGER_AVG"
    DANGER_DELTA=$(awk "BEGIN {printf \"%.1f\", ($APH_P_AVG - $DANGER_AVG) * 100 / $APH_P_AVG}")
    echo ""
    echo "  → --danger is ${DANGER_DELTA}% faster than safe on this workload"
    echo "════════════════════════════════════════════════════════════════"
    echo "(php not found — skipped ZendVM comparison; install php for full comparison)"
fi

echo ""
