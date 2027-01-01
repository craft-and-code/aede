use super::*;

#[test]
fn confirmation_requires_the_complete_word_on_the_first_line() {
    for (reply, expected) in [
        ("", false),
        ("\n", false),
        ("y\n", false),
        ("yes please\n", false),
        ("no\nyes\n", false),
        (" YES \r\n", true),
    ] {
        let mut prompt = Vec::new();
        assert_eq!(confirm(reply.as_bytes(), &mut prompt).unwrap(), expected);
        assert_eq!(prompt, b"  Type \"yes\" to confirm: ");
    }
}

#[test]
fn a_rebuild_keeps_the_data_directory_and_every_literal_root() {
    let data = Path::new("other library");
    let absolute = std::path::absolute(data).unwrap();
    let command = rebuild_arguments(data, ["a'b", "--replace", "$HOME"])
        .unwrap()
        .unwrap();
    assert_eq!(
        command,
        format!(
            "--data {} -- 'a'\\''b' '--replace' '$HOME'",
            shell_arg(&absolute.to_string_lossy())
        )
    );
    assert!(
        rebuild_arguments(data, Vec::<String>::new())
            .unwrap()
            .is_none()
    );
}

#[test]
fn controls_cannot_start_a_second_command_line() {
    assert_eq!(
        shell_arg("first\nnext\t\\'\x1b"),
        r"$'first\nnext\t\\\'\033'"
    );
}
