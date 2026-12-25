<?php
// libc: PRNG (renamed — srand/rand are real PHP builtins too)
#[Extern(null, "srand")] function c_srand(cuint $seed): void {}
#[Extern(null, "rand")] function c_rand(): cint {}
