<?php
// libc: environment (renamed — getenv is a real PHP builtin too)
#[Extern(null, "getenv")] function c_getenv(cstr $name): cstr {}
