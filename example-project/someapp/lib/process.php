<?php
// libc: process/time info
// time/srand/rand are renamed (c_*) because they collide with real PHP
// builtins of the same name — #[Extern(lib, "real_symbol")] links to the
// actual C function while keeping the PHP-visible name collision-free.
#[Extern] function getpid(): cint {}
#[Extern(null, "time")] function c_time(cptr $tloc): clong {}
