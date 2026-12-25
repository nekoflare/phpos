<?php
puts("=== someapp: aPHP native <-> libc FFI demo ===");

c_srand(c_time(null) + getpid());
$roll = c_rand() % 20 + 1;
echo "You rolled a d20: ";
echo $roll;
puts("");

$power = llround(c_pow(2.0, $roll));
echo "2^roll via libm = ";
echo $power;
puts("");

$user = c_getenv("USER");
puts("Hello, ");
puts($user);
