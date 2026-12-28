//! The callback a background producer wakes its consumer with.

use std::sync::Arc;

/// Called on the producer's own thread once there is something for the
/// consumer to look at, which may turn out to be nothing.
pub type NotifyFn = Arc<dyn Fn() + Send + Sync>;
