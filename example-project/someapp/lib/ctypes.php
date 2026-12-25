<?php
// Marker types for #[Extern] declarations below. Never instantiated —
// they exist purely so real PHP type-hint resolution (and IDE tooling)
// sees a real class instead of flagging cint/cdouble/etc. as undefined.
class cint {}
class cuint {}
class clong {}
class csize_t {}
class cdouble {}
class cbool {}
class cstr {}
class cptr {}
