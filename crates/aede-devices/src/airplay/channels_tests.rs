use super::*;
#[test]
fn timing_replies_echo_the_request_origin_and_refuse_other_packet_types() {
    let mut request = [0; 32];
    request[..4].copy_from_slice(&[0x80, 0xd2, 0, 7]);
    request[24..].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    let response = timing_reply(&request).unwrap();
    assert_eq!(&response[..4], &[0x80, 0xd3, 0, 7]);
    assert_eq!(&response[8..16], &request[24..]);
    assert_eq!(&response[16..24], &response[24..]);
    assert!(timing_reply(&request[..31]).is_err());
    request[1] = 0xd3;
    assert!(timing_reply(&request).is_err());
}
