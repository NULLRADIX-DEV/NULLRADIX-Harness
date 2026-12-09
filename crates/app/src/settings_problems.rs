//! The refusals the settings rows share.

use nullradix_domain::FieldError;

use crate::{AppError, FieldProblem};

/// A `settings-invalid` refusal naming the fields.
pub(crate) fn settings_invalid(detail: &'static str, fields: Vec<FieldProblem>) -> AppError {
    AppError::invalid("settings-invalid", detail).with_fields(fields)
}

/// A present `null` is refused: a field is set or left out.
pub(crate) fn null_refused(detail: &'static str, fields: &[&str]) -> AppError {
    settings_invalid(
        detail,
        fields
            .iter()
            .map(|field| FieldProblem {
                field: (*field).to_owned(),
                message: String::from("must not be null; leave the field out to keep it"),
            })
            .collect(),
    )
}

/// The fields a domain check refused.
pub(crate) fn refused(detail: &'static str, errors: Vec<FieldError>) -> AppError {
    settings_invalid(
        detail,
        errors
            .into_iter()
            .map(|error| FieldProblem {
                field: error.field,
                message: error.message,
            })
            .collect(),
    )
}
