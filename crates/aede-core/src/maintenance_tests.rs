use super::*;
#[test]
fn preview_and_forgetting_agree_on_source_pending_and_folder_scope() {
    let mut c = Catalog::default();
    c.files.push(crate::model::AudioFile {
        path: "/music/known.flac".into(),
        ..Default::default()
    });
    c.analyses = [
        ("/music/known.flac", "flaccompagnon"),
        ("/music/missing.flac", "flaccompagnon"),
        ("/other/missing.flac", "other"),
    ]
    .map(|(path, source)| FileAnalysis {
        path: path.into(),
        source: source.into(),
        ..Default::default()
    })
    .to_vec();
    assert_eq!(analysis_items(&c, Some("flaccompagnon"), true).len(), 1);
    assert_eq!(
        forget_analyses(&mut c, Some("flaccompagnon"), true, &["/music".into()]),
        1
    );
    assert_eq!(c.analyses.len(), 2);
    assert_eq!(c.analyses[0].path, "/music/known.flac");
    assert_eq!(analysis_items(&c, None, false).len(), 2);
    assert_eq!(forget_analyses(&mut c, None, false, &[]), 2);
    assert!(analysis_items(&c, None, false).is_empty());
}
