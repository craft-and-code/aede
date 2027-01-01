use super::*;
const SECRET: &str = "primary test password";

#[test]
fn secondary_approval_is_bound_to_both_administrators() {
    let mut store = Accounts::bootstrap("first", SECRET, 1).unwrap();
    store
        .create("second", "different password", Role::Administrator, 2)
        .unwrap();
    let owner = store.find("second").unwrap().id.clone();
    assert!(Approval::verify(&store, &owner, None).is_none());
    assert!(Approval::verify(&store, &owner, Some("different password")).is_none());
    let approval = Approval::verify(&store, &owner, Some(SECRET)).unwrap();
    assert!(approval.current(&store, &owner));
    assert!(!approval.current(&store, LOCAL_OWNER));
    let mut revoked = store.clone();
    revoked.revoke("second", 3).unwrap();
    assert!(!approval.current(&revoked, &owner));
    store.revoke("first", 4).unwrap();
    assert!(!approval.current(&store, &owner));
}

#[test]
fn primary_needs_no_password_and_users_cannot_borrow_authority() {
    let mut store = Accounts::bootstrap("first", SECRET, 1).unwrap();
    let approval = Approval::verify(&store, LOCAL_OWNER, None).unwrap();
    assert!(approval.current(&store, LOCAL_OWNER));
    assert!(!approval.current(
        &Accounts::bootstrap("first", SECRET, 1).unwrap(),
        LOCAL_OWNER
    ));
    store
        .create("reader", "different password", Role::User, 2)
        .unwrap();
    assert!(Approval::verify(&store, &store.find("reader").unwrap().id, Some(SECRET)).is_none());
}
