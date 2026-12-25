<?php
// libm: floating point (pow renamed — it's a real PHP builtin too)
#[Extern("m", "pow")] function c_pow(cdouble $base, cdouble $exp): cdouble {}
#[Extern("m")] function llround(cdouble $x): clong {}
