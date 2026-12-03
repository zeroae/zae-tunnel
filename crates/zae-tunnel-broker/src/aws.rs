//! What every call to AWS has in common.

use std::time::{Duration, UNIX_EPOCH};

use aws_sdk_dynamodb::{error::DisplayErrorContext, types::AttributeValue};
use aws_smithy_async::time::SharedTimeSource;
use aws_smithy_types::timeout::TimeoutConfig;
use aws_types::SdkConfig;

use crate::answer::Refusal;

/// How long a call to AWS may take, and how long with the SDK's retries.
const ATTEMPT: Duration = Duration::from_secs(3);
pub(crate) const OPERATION: Duration = Duration::from_secs(5);

/// The configuration, with those times.
pub(crate) fn timed(config: &SdkConfig) -> SdkConfig {
    let timeouts = TimeoutConfig::builder()
        .operation_attempt_timeout(ATTEMPT)
        .operation_timeout(OPERATION);
    config.to_builder().timeout_config(timeouts.build()).build()
}

/// The time since 1970.
pub(crate) fn now(clock: &SharedTimeSource) -> Duration {
    clock.now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

pub(crate) fn text(value: impl ToString) -> AttributeValue {
    AttributeValue::S(value.to_string())
}

pub(crate) fn number(value: u64) -> AttributeValue {
    AttributeValue::N(value.to_string())
}

/// Logs what failed. The caller is told only that it did.
pub(crate) fn failed<E: std::error::Error>(what: &'static str) -> impl FnOnce(E) -> Refusal {
    move |error| {
        tracing::error!("{what}: {}", DisplayErrorContext(error));
        Refusal::Unavailable
    }
}
