use crate::models::TaskStatus;

pub fn validate_transition(from: TaskStatus, to: TaskStatus) -> bool {
    use TaskStatus::*;
    if from == to {
        return true;
    }
    if from.is_terminal() {
        return false;
    }
    matches!(
        (from, to),
        (Draft, Queued)
            | (Queued, Blocked)
            | (Queued, Leased)
            | (Queued, HumanReviewRequired)
            | (Queued, Cancelled)
            | (Blocked, Queued)
            | (Blocked, Cancelled)
            | (Leased, Running)
            | (Leased, Queued)
            | (Running, AgentCompleted)
            | (Running, Failed)
            | (Running, TimedOut)
            | (Running, Cancelled)
            | (AgentCompleted, ReviewQueued)
            | (AgentCompleted, HumanReviewRequired)
            | (AgentCompleted, Completed)
            | (AgentCompleted, Failed)
            | (ReviewQueued, UnderReview)
            | (ReviewQueued, HumanReviewRequired)
            | (UnderReview, Approved)
            | (UnderReview, NeedsRevision)
            | (UnderReview, Rejected)
            | (UnderReview, HumanReviewRequired)
            | (NeedsRevision, Queued)
            | (HumanReviewRequired, Approved)
            | (HumanReviewRequired, Rejected)
            | (HumanReviewRequired, Queued)
            | (HumanReviewRequired, ReviewQueued)
            | (Approved, Completed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permits_happy_path() {
        assert!(validate_transition(TaskStatus::Queued, TaskStatus::Leased));
        assert!(validate_transition(
            TaskStatus::Running,
            TaskStatus::AgentCompleted
        ));
        assert!(validate_transition(
            TaskStatus::Approved,
            TaskStatus::Completed
        ));
    }
    #[test]
    fn terminal_states_do_not_leave() {
        assert!(!validate_transition(
            TaskStatus::Completed,
            TaskStatus::Queued
        ));
        assert!(!validate_transition(TaskStatus::Failed, TaskStatus::Queued));
    }
}
