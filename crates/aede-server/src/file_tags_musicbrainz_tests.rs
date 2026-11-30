use super::*;
#[test]
fn proposals_retain_disc_positions_and_do_not_invent_absent_fields() {
    let release = json!({"title":"Fixture edition","date":"2001","artist-credit":[{"name":"Fixture band"}],"media":[{"position":2,"tracks":[{"position":1,"title":"Song"}]}]});
    let rows = proposals(&release);
    assert_eq!(rows[0]["fields"]["album"], json!(["Fixture edition"]));
    assert_eq!(rows[0]["fields"]["artist"], json!(["Fixture band"]));
    assert_eq!(rows[0]["disc"], 2);
    assert!(rows[0]["fields"].get("genre").is_none());
}
