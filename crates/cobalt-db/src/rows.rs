//! Translation between a domain model and a SurrealDB row.
//!
//! The models of [`cobalt_core::models`] carry their own identifier in an `id`
//! field, and SurrealDB reserves `id` for the record key. Rather than keep a
//! parallel set of persistence structs, the two are reconciled here:
//!
//! - going in, the `id` is lifted out of the serialised body and becomes the
//!   record key, so `organization:⟨ORG-4K7QX2M9⟩` addresses the row directly
//!   and no secondary index is needed for a lookup by identifier;
//! - coming out, [`SELECT_ID`] projects the key back to a plain string, which
//!   is written over the `id` field before the row is deserialised.
//!
//! Timestamps ride along as RFC 3339 strings — that is what chrono's serde
//! support produces — which also makes `ORDER BY` on a timestamp column
//! chronological.

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::error::DbResult;

/// Projection that every SELECT must carry so [`row_to_model`] can restore the
/// domain identifier.
///
/// `SELECT *` alone returns the key as a record link
/// (`organization:⟨ORG-4K7QX2M9⟩`), which no domain type can read;
/// `record::id` narrows it back to the bare string.
pub(crate) const SELECT_ID: &str = "*, record::id(id) AS cobalt_id";

/// Field the projection lands in.
const KEY_FIELD: &str = "cobalt_id";

/// Serialise `model` for a `CONTENT` clause, lifting out its `id`.
///
/// Returns the identifier — to be used as the record key — together with the
/// remaining body. Models keyed by something other than their own `id`
/// (credentials, preferences) simply have no `id` field, and the caller
/// supplies the key.
///
/// # Errors
/// [`DbError::Serialization`] when the model cannot be serialised.
pub(crate) fn split_id<T: Serialize>(model: &T) -> DbResult<(Option<String>, Value)> {
    let mut body = serde_json::to_value(model)?;
    let id = body
        .as_object_mut()
        .and_then(|object| object.remove("id"))
        .and_then(|id| id.as_str().map(str::to_owned));
    Ok((id, body))
}

/// Serialise `model` for a `CONTENT` clause, discarding any `id` field.
///
/// # Errors
/// [`DbError::Serialization`] when the model cannot be serialised.
pub(crate) fn content_of<T: Serialize>(model: &T) -> DbResult<Value> {
    Ok(split_id(model)?.1)
}

/// Rebuild a model from a row produced by a SELECT carrying [`SELECT_ID`].
///
/// # Errors
/// [`DbError::Serialization`] when the row does not match the model.
pub(crate) fn row_to_model<T: DeserializeOwned>(mut row: Value) -> DbResult<T> {
    if let Some(object) = row.as_object_mut() {
        if let Some(key) = object.remove(KEY_FIELD) {
            object.insert("id".to_string(), key);
        }
    }
    Ok(serde_json::from_value(row)?)
}

/// Rebuild every model in `rows`.
///
/// # Errors
/// [`DbError::Serialization`] when any row does not match the model.
pub(crate) fn rows_to_models<T: DeserializeOwned>(rows: Vec<Value>) -> DbResult<Vec<T>> {
    rows.into_iter().map(row_to_model).collect()
}

/// Rebuild the single model in `rows`, if there is one.
///
/// # Errors
/// [`DbError::Serialization`] when the row does not match the model.
pub(crate) fn first_row_to_model<T: DeserializeOwned>(rows: Vec<Value>) -> DbResult<Option<T>> {
    rows.into_iter().next().map(row_to_model).transpose()
}
