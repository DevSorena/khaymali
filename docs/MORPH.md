# MORPH: unilateral packet-size morphing for SBS-X

Enable with `KHAYMALI_MORPH=auto` (or `quic`, `video`, `web`) on the side that should disguise its datagram sizes; `off` is the default and leaves the wire byte-identical to before.

* Wire: `sealed SBS-X frame || random pad || 2-byte trailer`. The datagram size is taken from a grid derived from the PSK, the epoch and the family; the trailer is the real frame length XOR a keyed mask of the 8 bytes in front of it.
* Receiver: tries the plain frame first, then removes the trailer and tries the inner frame. It needs no configuration, so upgrade order does not matter. A side with MORPH off still reads morphed frames; replies stay plain until it is switched on too.
* `auto`: the family for each epoch (`KHAYMALI_MORPH_EPOCH_SECS`, 60..86400, default 600) is chosen by the carrier bandit from arms `morph-quic`, `morph-video`, `morph-web`, fed by the link quality SBS-X measures. Learned state persists in `KHAYMALI_LEARN_STATE`.
* Timing: the pacing gap between bursts is multiplied by a random 0.6x..1.6x while MORPH is on. Under censor pressure >= 0.5 each keepalive also sends 1-3 chaff datagrams (the receiver drops them).
* Not covered: TCP carriers, content (already encrypted), inter-packet timing inside a burst. Costs bandwidth: small frames are padded up to the next grid size.

* Every client process mixes a random salt into its grid and shifts its epoch boundary, so clients sharing a PSK are not correlated by grid or by when it changes. The keepalive interval varies between 0.5x and 1.2x while MORPH is on.
