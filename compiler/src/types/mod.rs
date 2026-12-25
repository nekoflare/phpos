/// aPHP type system representation.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AphpType {
    Int,
    Float,
    String,
    Bool,
    Null,
    Array,
    Object,
    Callable,
    Iterable,
    Mixed,
    Void,
    Never,
    Nullable(Box<AphpType>),
    Union(Vec<AphpType>),
    Intersection(Vec<AphpType>),
    Named(String),
}

#[allow(dead_code)]
impl AphpType {
    /// Returns true if this type can be null.
    pub fn is_nullable(&self) -> bool {
        matches!(self, AphpType::Nullable(_) | AphpType::Null | AphpType::Mixed)
    }

    /// Returns true if this type is a scalar.
    pub fn is_scalar(&self) -> bool {
        matches!(self, AphpType::Int | AphpType::Float | AphpType::String | AphpType::Bool)
    }
}
