<?php
// C type markers for #[Extern] signatures. Everything crossing the C
// boundary is a 64-bit integer (clong) or a string literal (cstr).
class clong
{
}
class cstr
{
}
