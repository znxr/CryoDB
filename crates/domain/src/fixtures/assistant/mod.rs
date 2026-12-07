mod build;
mod catalog;
mod churn;
mod conversations;

use crate::Conversation;

pub use catalog::{assistant_models, assistant_suggestions, assistant_tools};

pub fn conversations() -> Vec<Conversation> {
    vec![
        churn::conversation(),
        conversations::legacy_erp_tls(),
        conversations::journey_memory_limit(),
        conversations::refund_rate(),
        conversations::order_quality_checks(),
    ]
}
