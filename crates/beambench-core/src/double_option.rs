//! Decode a nullable patch field. A missing key uses the field's serde
//! default. A present key can set a value or explicitly clear it with null.
use serde::{Deserialize, Deserializer};

pub(crate) fn deserialize<'de, T, D>(de: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(de).map(Some)
}
