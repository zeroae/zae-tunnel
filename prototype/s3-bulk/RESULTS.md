# Results: what does a bulk transfer over S3 deliver, measured? (issue #28)

Throwaway measurements, 2026-12-02 08:33 to 09:40 UTC (bucket and role created 08:33; all transfers 08:37 to 08:56; 09:40 teardown, the gap is the wait for the credential-expiry test), account `<account>`, bucket `<bucket>` (us-east-1), one Linux/arm64 machine (20 cores, load average 0.8 to 4 while measuring, other agents working) that holds **both** ends of every transfer. The box side is our own agent's registration code run as an ordinary process: it registered as a managed node (`mi-…`, tag `zae-tunnel=bulk`) and **every S3 call and every presigned URL on the box side used the node's role credentials**. The client side held no AWS credentials (the binary refuses to start with any `AWS_*` variable in its environment) and used only presigned URLs handed to it over a local control socket. Every transfer was encrypted by the sender and SHA-256 verified at both ends (`sha_ok=True` in all rows below; 0 retries). Bytes moved to or from S3: **about 26.9 GB** of the 30 GB budget. Raw: `results/runs.jsonl`; `python3 summary.py` prints every table.

**Both ends are this one machine, so every byte crosses the uplink twice** (up to S3, then down from S3). Raw S3 speed from here, no encryption, 8 MiB multipart parts, 8 in parallel: **82 MB/s up and 99 MB/s down for 1 GB** (100 MB: up 43 / 77 / 67 / 58 / 74 / 72 and down 77 / 55 / 69 / 95 / 79 / 96 for 1 / 4 / 8 / 8 / 8 / 16 parallel parts, so about ±20 % noise). All rates here are for this machine's link; the portable figure is the ratio to that baseline.

## Headline

1. **S3 delivers what the link delivers, with the encryption free.** Pipelined (a stream cut into 4 MiB objects, 8 uploads in flight), 1 GB went at **103 MB/s each way** (87 to 91 MB/s with 8 MiB chunks and 4 in flight), which is about the raw downlink speed of this machine (99 MB/s) and above the raw uplink (82): upload and download of different chunks overlap. As one whole object (upload it all, then download it all) 1 GB took 21 to 22 s, **45 to 48 MB/s overall**, which is the raw upload time plus the raw download time (12.2 + 10.1 s = 22.3 s): no loss to encryption or to our code. The tunnel's own figures for comparison (#24): 64 to 76 MB/s down and 41 to 100 MB/s up per session with our code at both ends, 0.7 to 0.8 MB/s with AWS's. So **the S3 path matches or beats the tunnel's best per-session rate, on the same machine.**
2. **What it costs is delay, not rate.** A whole object cannot be read before it is complete: its first plaintext byte arrives after the whole upload (10 MB 0.6 to 0.8 s, 100 MB about 2 s, 1 GB 11 to 12.5 s), because **an object being assembled by multipart upload is invisible (404) until `CompleteMultipartUpload`**. A stream as a pipeline of objects starts arriving at once: first byte 0.2 s (256 KiB chunks) to 0.4 s (4 MiB), and a chunk's last byte is delivered **80 ms (256 KiB), 110 ms (1 MiB), 200 to 260 ms (4 MiB), 330 ms (8 MiB), 530 ms (16 MiB)** after the sender has it, against 0.01 ms for the same message on the control socket. A byte waits in addition for its own chunk to fill.
3. **The box can do it with the credentials it already has**, no extra secret: the node's role credentials (3,600 s each time they are requested) presign GET, PUT (single and multipart parts), POST (create/complete) and DELETE locally; S3 accepted all of them. **A presigned URL can name 7 days but dies with the credentials that signed it** (measured, see below). **The role's S3 access can be confined to the node's own prefix** with `${aws:userid}` (`<role id>:<instance id>`): other prefixes, the bucket root and listing the bucket were all refused (403 AccessDenied).
4. **Cost: about $0.09 per GB, of which $0.09 is transfer out to the Internet.** S3 requests add $0.0003 to $0.0013 per GB (chunk size 16 down to 4 MiB), storage for the minutes an object lives is below $0.00001, DELETE is free. CloudFront in front of the download saves only $0.005 per GB ($0.085 against $0.09) and adds $0.00012 to $0.00024 per GB in requests (8 to 4 MiB chunks).
5. **What it asks of the box, the client and the app** is in the last section: in short, the box needs a node role with a prefix-scoped S3 policy and one handoff message per object (1.4 to 2.8 KB); the client needs only HTTPS and a cipher; a **large or fast byte stream can be moved onto S3 without the app knowing**, at 0.1 to 0.5 s of extra delay and $0.09 per GB, but a whole-object transfer (a file, a response with a known length) is an explicit call.

## 1. Credentials and prefix scoping (`results/probe.jsonl`, `results/policy.json`)

Role `PowerUserPB-zae-tunnel-bulk-node` (trusted by `ssm.amazonaws.com`, boundary `PowerUserAccess`): `ssm:UpdateInstanceInformation`, the four `ssmmessages` channel actions, and S3 only on `arn:aws:s3:::<bucket>/${aws:userid}/*` (Get, Put, Delete, AbortMultipartUpload, ListMultipartUploadParts) plus `ListBucket` and `ListBucketMultipartUploads` on the bucket where `s3:prefix` matches `${aws:userid}/*`. STS `GetCallerIdentity` with the node's credentials answers `userid = <role id>:mi-…`, `arn = …:assumed-role/PowerUserPB-zae-tunnel-bulk-node/mi-…`: the session name is the instance id, so **each node has a prefix of its own with no policy per node**.

| Probe (node credentials, presigned URLs) | Result |
|---|---|
| single PUT of 1 MiB, own prefix | 200 |
| multipart: create, UploadPart x N, complete, all presigned by the node | 200 (every transfer in this study) |
| abort of an in-progress multipart upload, own prefix | 204 |
| GET of a multipart object before it is completed | **404** (after: 200) |
| GET with `X-Amz-Expires=604800` (7 days), right away | 200; the credentials had 3,600 s left |
| GET / PUT / DELETE under another node's prefix | **403 AccessDenied** each |
| GET of a real object (seeded with the setup profile) under a foreign prefix | **403 AccessDenied** |
| PUT a key at the bucket root | **403 AccessDenied** |
| list the bucket with no prefix / with a foreign prefix | **403 / 403**; list with the node's own prefix: 200 |
| `ListBucketMultipartUploads` with the prefix condition | **403** (the `s3:prefix` condition does not match this action, so the node **cannot list its own incomplete uploads**; granting it unconditionally would show it the key names of other nodes' uploads, **inferred**, not tried) |

Presigning needs no network call, so presigning another node's key succeeds; the refusal comes when the URL is used.

**How long can a presigned URL live?** Node credentials last 3,600 s and each `RequestManagedInstanceRoleToken` call returned a fresh set with 3,600 s. A URL presigned with `X-Amz-Expires=604800` was accepted at once. **Measured:** the same URL (minted 08:37:26, 7 days requested) used 55 minutes later still passed authentication (the object had been deleted, so S3 answered 404 NoSuchKey, not 403), and used 62 minutes later was refused: **400 ExpiredToken, "The provided token has expired"** (`results/probe_old.jsonl`). So in practice **a URL lives at most 60 minutes, and less by however old the credentials are**; it is cheap to mint another, so the app should hand out short expiries (5 to 15 minutes) anyway: a presigned URL, including the DELETE one, is a bearer grant for its one object until then.

## 2. Whole-object transfers, each way (encryption included in the times)

Sender encrypts (age payload format, 64 KiB segments, see section 4) and uploads parts of 8 MiB in parallel (**8 at a time**); the receiver downloads ranges of the same size 8 at a time, decrypts, hashes in order. "First plaintext byte" is when the first part is decrypted at the receiver, counted from the moment the sender starts (encrypting and uploading); "total" is until the last byte is delivered. The sender's plaintext is generated and hashed before the clock starts.

| Direction | Size | Runs | First plaintext byte (ms) | Total (s) | MB/s overall | Raw up + down, serially (s) |
|---|---|---|---|---|---|---|
| box → client | 10 MB | 1 | 614 | 0.65 | 15.5 | |
| box → client | 100 MB | 3 | 2,166 / 1,991 / 2,090 | 2.96 / 2.58 / 2.67 | 33.8 / 38.7 / 37.5 | 2.4 to 3.2 |
| box → client | 1 GB | 1 | 12,482 | 21.98 | 45.5 | 22.3 |
| client → box | 10 MB | 1 | 823 | 0.82 | 12.1 | |
| client → box | 100 MB | 3 | 1,754 / 2,169 / 2,086 | 2.73 / 2.72 / 2.53 | 36.6 / 36.8 / 39.6 | 2.4 to 3.2 |
| client → box | 1 GB | 1 | 11,011 | 20.70 | 48.3 | 22.3 |

Part size and parallelism, 100 MB, one run each (total s, MB/s): 1 part at a time 4.20 s / 23.8 down and 4.44 s / 22.5 up; **4 at a time** 2.55 / 39.3 and 2.78 / 36.0; **8** (table above) 2.6 to 3.0 / 34 to 39; **16** 2.49 / 40.2 and 2.38 / 42.0; 8 at a time with **16 MiB parts** 2.55 / 39.3 and 2.63 / 38.0. So **one part at a time loses 40 %; 4 or more is flat** within the noise on a link this size. Parts of 8 MiB were used everywhere else (S3 requires at least 5 MiB for all but the last).

CPU, client and box together 1 GB: 11.9 CPU-s down, 11.9 up; 0.6 + 0.6 for 100 MB. First and 10 MB runs include opening TLS connections.

## 3. A stream carried as a pipeline of objects

The sender cuts a stream into chunks, encrypts each, uploads it as its own object (single PUT) with at most N uploads in flight, and sends one JSON handoff line per uploaded chunk on the control socket; the receiver downloads (at most N at once), decrypts, delivers **in order**, hashes, and deletes the object (presigned DELETE for the client; the box's own credentials for the box). The sender's data is in memory (no disk, no app); it is generated and hashed before the clock starts.

**Delay** is measured from the moment the sender has a chunk and starts to encrypt it (`t_ready`) to the moment the receiver delivers it in order. In an **unpaced** run the source is faster than S3, so chunks queue behind the in-flight limit and the delay includes that queue; it is the figure for a backlog, not for the S3 hop. The **paced** runs (the stream produced at 8 MB/s, below what S3 can do) are the clean measure of the extra delay.

### Rate by chunk size and uploads in flight (192 MB per run, each way, MB/s overall; one run each)

| Chunk | in flight | box → client | client → box |
|---|---|---|---|
| 4 MiB | 1 | 34.0 | 34.1 |
| 4 MiB | 4 | 75.8 | 80.6 |
| 4 MiB | 8 | 79.7 | **82.4** |
| 8 MiB | 1 | 28.8 | 31.1 |
| 8 MiB | 4 | 78.7 | 71.2 |
| 8 MiB | 8 | 72.4 | 72.5 |
| 16 MiB | 1 | 39.6 | 38.4 |
| 16 MiB | 4 | 72.8 | 66.8 |
| 16 MiB | 8 | 62.9 | 61.2 |

These runs last 2.3 to 6.7 s, so the start-up of the pipeline (the first chunk's round trip) is in every number; the 1 GB runs below are the sustained rates. **One upload in flight is round-trip bound (28 to 40 MB/s); 4 in flight reaches the plateau; 8 helps only at 4 MiB; 16 MiB chunks are slower** (fewer objects to overlap, a longer fill). The tables in `summary.py` also print a "steady" column (middle half of the chunks); it is **not reliable below 1 GB** (a reorder buffer delivers in bursts) and is quoted only for 1 GB.

### 1 GB stream, each way

| Direction | Chunk | in flight | First byte (ms) | Total (s) | MB/s overall | MB/s steady (middle half) | Delay p50 / p95 / max (ms, backlog) | CPU client / box (s) |
|---|---|---|---|---|---|---|---|---|
| box → client | 4 MiB | 8 | 477 | 9.73 | **102.8** | 110.8 | 783 / 1,245 / 1,693 | 7.0 / 5.5 |
| box → client | 8 MiB | 4 | 658 | 11.46 | 87.2 | 94.7 | 728 / 991 / 1,201 | 6.6 / 5.6 |
| client → box | 4 MiB | 8 | 629 | 9.78 | **102.2** | 115.0 | 857 / 1,173 / 1,500 | 5.8 / 7.2 |
| client → box | 8 MiB | 4 | 844 | 10.97 | 91.2 | 94.4 | 698 / 885 / 938 | 5.6 / 6.6 |

The first byte here is queued behind the other chunks in flight; with one chunk in flight it was 325 to 408 ms (4 MiB) and 654 to 799 ms (8 MiB).

### The extra delay a byte sees (paced at 8 MB/s, 4 in flight; box → client / client → box)

| Chunk | First byte (ms) | Chunk delay p50 / p95 / max after it is ready (ms) |
|---|---|---|
| 256 KiB (16 MB run) | 228 / 203 | 79 / 142 / 195 and 80 / 185 / 293 |
| 1 MiB (16 MB run) | 343 / 355 | 110 / 153 / 211 and 115 / 222 / 223 |
| 4 MiB (64 MB run) | 901 / 926 | 196 / 253 / 375 and 263 / 341 / 401 |
| 8 MiB | 1,451 / 1,519 | 327 / 381 / 401 and 330 / 355 / 469 |
| 16 MiB | 2,715 / 2,818 | 524 / 532 / 616 and 540 / 560 / 719 |

**The control socket** carries the same 2.8 KB line in **0.008 ms** one way (p50, loopback, `results/ctlping.json`). So the S3 hop adds about the time to upload and download one chunk plus two request round trips: roughly 70 ms (floor, small chunks) plus the chunk size over the link rate. A byte also waits for its chunk to fill: at 8 MB/s a 4 MiB chunk takes 0.52 s to fill, so the first byte of a chunk is delivered about 0.7 s after it was produced, its last byte about 0.2 s after; at 100 MB/s the fill is 40 ms. Small chunks cut the delay and multiply the requests (3,815 PUTs and GETs per GB at 256 KiB: $0.0191 for PUTs, $0.0015 for GETs, section 6).

**Can a transfer stream?** Not as one object: a multipart object is invisible until completed, and one chunk object is only complete when its PUT returns. **Yes as a pipeline of objects**, where the receiver starts as soon as the first handoff arrives (first byte 0.2 to 0.4 s).

**Handoff size**: 2.8 KB per chunk when the sender hands over a presigned GET and a presigned DELETE URL (box → client; each URL carries the node's 1.1 KB session token), 1.4 KB per chunk the other way (the box issues all PUT URLs for the transfer in one message at the start, then the client sends a 150-byte notice per chunk). That is 0.03 % to 0.07 % of the bytes at 4 MiB chunks, and 0.5 % to 1 % at 256 KiB chunks. The URLs could be shorter (the token could be sent once; not tried).

## 4. Encryption

**Construction:** the payload format of **age v1** (https://age-encryption.org/v1, "Payload"): the object is a 16-byte random nonce followed by 64 KiB plaintext segments each sealed with **ChaCha20-Poly1305**, the nonce of a segment being an 11-byte big-endian counter and a final byte that is 1 on the last segment, the payload key being `HKDF-SHA256(file key, salt = the 16-byte nonce, info = "payload")`. This is the **STREAM** construction (Hoang, Reyhanitabar, Rogaway, Vizár, "Online Authenticated-Encryption and its Nonce-Reuse Misuse-Resistance", CRYPTO 2015) as age uses it. Code: RustCrypto `chacha20poly1305` 0.10 and `hkdf` 0.12. **What is ours, not published:** age wraps a random file key in recipient stanzas; we have no recipients, so the file key is `HKDF-SHA256(transfer key, info = "zae-tunnel-bulk object <object name>")`, where the transfer key is the 32 random bytes the sender sends over the control socket. So each object has its own key, and the object's name (run and chunk index) is bound to it; a chunk swapped to another name should fail to authenticate (inferred, not tested). The **end** message with the chunk count (and, in this prototype, the stream's SHA-256) is what tells the receiver a stream is complete; a truncated stream is not detectable from the objects alone. A product should take age's header with a real recipient (an X25519 recipient fits the Noise key of ADR 0003) rather than our derivation step, **inferred**, not tried. We did not use the `age` crate.

Segments are independent given their counter, so a multipart part is encrypted, and a ranged download decrypted, on its own (the part boundaries are multiples of 65,552 ciphertext bytes).

**Its own throughput** (`results/cryptbench.jsonl`, 512 MB, two runs): encrypt 620 / 624 MB/s and decrypt 620 / 624 MB/s on one core; **4.1 / 4.2 GB/s on 8 threads**; SHA-256 573 MB/s; generating the test data 1.2 to 1.4 GB/s. The measured path does not depend on any of them: 1 GB each way used 5.5 to 7.2 CPU-seconds per process over 10 to 22 s, that is **0.3 to 0.7 of one core out of 20**, including TLS, the hash and the copies, and the encryption is about 1.6 of those CPU-seconds. At 100 MB/s one core of encryption (620 MB/s) is 16 %. **The rate limit is the link and S3's request round trips, not our code**, which is also why 4 or 8 in flight reach the same plateau.

Ciphertext is 0.024 % larger than plaintext (16 bytes per 64 KiB plus a 16-byte header). **What S3 and AWS still see:** object sizes, names, the number and timing of chunks (the shape of the traffic), and who fetched them. They cannot read or alter the data.

## 5. Housekeeping (`results/housekeeping.txt`, `results/bucket_config.txt`)

- **Normal runs leave nothing**: the receiver deletes each chunk object (presigned DELETE from the handoff, or the box's own credentials) after it has the data; the whole object is deleted after it is read. The bucket held 0 objects of the node's after the whole matrix. **Who deletes:** the receiver after it has decrypted, by presigned DELETE (the sender's handoff carries the URL, 1.4 KB) or its own credentials; the sender cannot know the data arrived without an acknowledgement, which is one more message per chunk on the control socket and more state. **Deletion by the receiver is what this prototype used; deletion by the sender after an acknowledgement was not built**. The lifecycle rule is the backstop.
- **Interrupted transfers leave data behind, and neither end notices.** (A) The receiver (client) killed 1.2 s into a 192 MB pipeline: the box went on uploading and **38 chunk objects, 158 MB**, stayed. (C) The box killed 0.9 s into the upload direction: the client went on and uploaded **all 46 chunks, 192 MB**. (B2) The sender killed during a multipart upload: **an incomplete upload with 9 parts, 75.5 MB**, which `list-objects-v2` does not show but S3 stores and bills. The node's own credentials listed and deleted its 84 leftover objects (`box sweep`); **it could not list the incomplete upload** (see section 1) and could abort it only with the upload id it was given.
- **The lifecycle rule's one-day granularity**: the rule (`expire-1d`: expire after 1 day, abort incomplete multipart uploads after 1 day) is evaluated in whole days at midnight UTC. A fresh object's PUT answered `x-amz-expiration: expiry-date="Fri, 04 Dec 2026 00:00:00 GMT"` for an object created Wed 02 Dec at about 08:40 UTC: **about 39 hours; in general between 24 and 48 hours**. So a killed transfer's ciphertext stays for up to two days, not minutes. It is unreadable without the key, and it costs $0.0015 for 1 GB for two days; the concern is bytes lying around, not money. (Day granularity is S3's documented lifecycle behaviour; the 39-hour figure is measured.)
- **What a product needs, inferred**: the sender stops uploading and aborts its multipart upload when the control channel closes (store the upload id), the receiver sweeps its prefix when it reconnects, and the lifecycle rule stays as the backstop. A rule shorter than one day does not exist.
- **Who can read objects meanwhile:** only the holder of the presigned URL (until it expires), the box's role (own prefix) and the account's administrators; and all they get is ciphertext.

## 6. Cost per GB (`cost.py`, `results/cost.json`)

Prices from the AWS bulk price lists (https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/{AmazonS3,AWSDataTransfer,AmazonCloudFront}/current/index.json, publication 2026-11-29 for AmazonS3), us-east-1 / United States, on-demand: S3 PUT/COPY/POST/LIST $0.005 per 1,000 requests; GET and others $0.0004 per 1,000; Standard storage $0.023 per GB-month (first 50 TB); **DELETE: no priced row in the list, and S3's pricing page says DELETE and CANCEL requests are free**; data transfer out to the Internet from us-east-1 **$0.09 per GB (first 10 TB per month)**, inbound free, S3 to CloudFront not charged; CloudFront data transfer out US **$0.085 per GB (first 10 TB)**, HTTPS requests $0.01 per 10,000, CloudFront to origin (upload through it) $0.02 per GB. AWS's monthly free allowances (100 GB Internet out; 1 TB CloudFront) are **not** applied: they are not in the price list rows I used.

Arithmetic for 1 GB (10⁹ bytes) of payload. Objects = 10⁹ / chunk size. PUT-class requests = objects (+2 for multipart: create and complete); GETs = objects (ranged GETs for the whole-object case). Storage = GB x minutes / (60 x 730) x $0.023.

| Case | Objects per GB | S3 requests | Storage | Transfer out to the Internet | **Total, direct** | Total, download through CloudFront |
|---|---|---|---|---|---|---|
| pipeline, 4 MiB chunks, objects live ~1 s | 238.4 | $0.001287 | $0.00000004 | $0.090 | **$0.0913** | $0.0865 |
| pipeline, 8 MiB chunks | 119.2 | $0.000644 | $0.00000004 | $0.090 | **$0.0906** | $0.0858 |
| pipeline, 16 MiB chunks | 59.6 | $0.000322 | $0.00000004 | $0.090 | **$0.0903** | $0.0854 |
| whole object, 8 MiB parts, lives 10 min | 119.2 | $0.000654 | $0.0000053 | $0.090 | **$0.0907** | $0.0858 |
| whole object, 16 MiB parts, lives 10 min | 59.6 | $0.000332 | $0.0000053 | $0.090 | **$0.0903** | $0.0854 |
| pipeline, 256 KiB chunks (not run for cost) | 3,815 | $0.0206 | ~0 | $0.090 | $0.111 | |

Example: 4 MiB chunks: 238.4 x $0.000005 = $0.001192 PUT + 238.4 x $0.0000004 = $0.0000954 GET = $0.001287. The direction does not matter: **the receiver's download is the egress**, to the client in one direction and to the box (which is outside AWS) in the other, so both cost $0.09 per GB. Through CloudFront the download is $0.085 plus $0.000001 per request (about $0.00024 per GB at 4 MiB chunks), so **CloudFront saves $0.005 per GB at the first tier** (more beyond 10 TB), and for the upload leg CloudFront to S3 would add $0.02 per GB. A 1 GB leftover kept two days by the lifecycle rule: $0.0015. For comparison, a Session Manager session to a node outside EC2 is billed about $0.05 per session (`prototype/rate/README.md`), not per GB.

## What this asks of an app

- **A whole object (a file, a response of known length) is an explicit call.** It is a different shape: nothing is readable until everything is uploaded and completed, the app must say "send this file", and the receiver gets a handoff with a URL. Its first byte arrives after the whole upload.
- **A large or fast byte stream can move onto S3 without the app knowing.** The pipeline is just another carrier of an ordered byte stream, with the chunk index as its sequence number: the client and agent decide per connection (say, when the sustained rate passes a threshold), cut the connection's bytes into chunks, and the app on either side sees the same TCP stream. Measured cost: **0.1 to 0.5 s of extra delay** (80 ms for 256 KiB chunks to 530 ms for 16 MiB, plus the time to fill a chunk, 0.5 s at 8 MB/s and 40 ms at 100 MB/s), a **rate of up to about 100 MB/s on this link with 4 MiB chunks and 4 to 8 uploads in flight**, $0.09 per GB, and one 1.4 to 2.8 KB message per chunk on the tunnel. Everything in a connection moved this way is delayed: a request and response protocol on the same connection (a long HTTP response, then the next request) feels every round trip as 0.2 to 0.5 s more, so it only suits connections that are mostly bulk; a connection can be moved back when its rate drops (not tried). **Inferred, not built**: switching an existing connection in the middle, and flow control back to the sender when the receiver is slow (the sender's in-flight limit was the only back-pressure here).
- **Box**: a node role with the prefix-scoped S3 policy (no secret beyond the node's credentials), presigning locally, an upload and download path, the sender's cleanup on a closed channel and the receiver's sweep. **Client**: HTTPS to S3 and the cipher; no AWS credentials (confirmed: the client binary ran with none and presigned URLs only). **Library/app**: the control channel must carry the key and the handoff; ADR 0003's rule that S3 holds only ciphertext is met by this prototype.
- The path has a bill and a trail the tunnel does not: S3 request logs and CloudTrail data events show object names and times, and a stolen presigned URL fetches (or deletes) that object's ciphertext until it expires.

## What I did not get to

- **A real WAN or a slow link.** Both ends are one machine, so a client behind a 10 MB/s link or a far region was not measured; CPU and encryption are not the limit here, so I expect the link to be, **inferred**. No second client machine.
- **CloudFront was computed, not created or measured**, as asked. Upload through CloudFront (signed URLs, origin access) was not looked at.
- **A second node** to test the refusal between two real nodes of the same role: I used a hand-named foreign prefix and an object put there with the setup profile. `${aws:userid}` carries the instance id, so a second node would have a different prefix, **inferred**. Also not tried: a policy that grants `ListBucketMultipartUploads` unconditionally, tags or other condition keys, S3 Express One Zone (which supports appending to an object and might make a single streaming object possible), parts under 5 MiB, chunks other than 0.25, 1, 4, 8 and 16 MiB, more than one transfer at once, S3 request-rate limits (a stream of 256 KiB chunks at 100 MB/s is 400 PUTs/s, well below S3's 3,500 per prefix per second, **inferred**), resuming a transfer, a sender that stops on a closed channel, deletion by the sender after an acknowledgement, and repeating the matrix (one run per cell, run-to-run noise of ±20 % on the raw baseline).
- **The delay of the chunk in the middle of a fast stream under load** (the backlog figures above mix queueing and S3; only the paced runs separate them).
- No SSM session was opened (none was needed); nothing here touches `zae-tunnel-sandbox-box` or its node.

## Teardown

Done 09:40 UTC (`teardown.sh`, output in `results/teardown.txt`): processes stopped by PID; bucket emptied (objects and incomplete multipart uploads) and deleted; node `mi-…` deregistered; activation deleted; role `PowerUserPB-zae-tunnel-bulk-node` and its inline policy deleted. Listing afterwards: bucket `HeadBucket` 404; buckets `zae-tunnel-bulk-*` none; managed nodes tagged `zae-tunnel=bulk` none; activations named `zae-tunnel-bulk` none; roles `PowerUserPB-zae-tunnel-bulk-*` none; the other `zae-tunnel-*` roles (`-sandbox-client`, `-sandbox-node`) still there, untouched.

Bytes moved: client counters 5.66 GB up and 5.66 GB down, box serving process 5.93 GB up and 5.76 GB down, plus 3.9 GB for the raw baseline runs, the probes and (estimated) the interrupted runs: **about 26.9 GB** in total, uploads and downloads both counted (`ledger.py`).
