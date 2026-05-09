use agent_controller::models::TaskStatus;
use agent_controller::workflow::validate_transition;

#[test]
fn queued_can_enter_security_approval() {
    assert!(validate_transition(
        TaskStatus::Queued,
        TaskStatus::HumanReviewRequired
    ));
}

#[test]
fn terminal_states_are_terminal() {
    assert!(!validate_transition(
        TaskStatus::Completed,
        TaskStatus::Queued
    ));
    assert!(!validate_transition(
        TaskStatus::TimedOut,
        TaskStatus::Queued
    ));
}
