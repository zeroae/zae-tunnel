# What the #480 prototype has in the account and on this machine (remove all of it)

us-east-1, profile zeroae-code/ZAEPowerUserAccess, tag zae-tunnel-prototype=480.

- [x] stacks `zae-tunnel-proto-480-broker` (KMS key: schedule only) and `-base` (bucket: empty it first)
- [x] stack `zae-tunnel-proto-480-edge`: VPC, t4g.nano + 8 GB gp3, VPC origin, distribution, function, KV store, 2 Lambdas with URLs, cert, wildcard records `*.proto480.dev.zeroae.com`
- [x] by hand: security group rule (VPC origin's group into the machine's), certificate validation CNAME left in the zone
- [x] SSM: the device containers' managed instances and activations (`zae-tunnel delete` on each), live sessions
- [x] log groups `/aws/lambda/zae-tunnel-proto-480-*` and the broker's
- [x] here: containers `zae-proto480-device*` (stopped), image `zae-proto480-device`, `work/`, `edge/target/`

All removed on 2026-12-16; see README.md, "Removed".
