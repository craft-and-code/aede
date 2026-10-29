use super::*;

#[test]
fn dependent_coupling_steps_restore_original_channel_vectors_in_reverse_order() {
    let mut channels: Vec<_> = (0..3).map(|_| DspChannel::new(6,6)).collect();
    // Original [1,2,3], forward coupled as pairs (0,1), then (0,2).
    for (channel, value) in channels.iter_mut().zip([3.0,-1.0,-1.0]) {
        channel.residue[0]=value;
    }
    let steps = [ChannelCouple {magnitude_ch:0,angle_ch:1},ChannelCouple {magnitude_ch:0,angle_ch:2}];
    inverse_coupling(&mut channels,&steps,1);
    assert_eq!(channels.iter().map(|c|c.residue[0]).collect::<Vec<_>>(),[1.0,2.0,3.0]);
}
