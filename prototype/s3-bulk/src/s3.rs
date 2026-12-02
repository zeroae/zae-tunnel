//! The box side's S3: everything is a SigV4 *query-string presign* made with the node's role credentials; the box
//! itself then uses its own presigned URLs, so it exercises exactly what a client would be handed.
use crate::net::*;
use crate::ssm::{self, Creds, Reg};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::sync::Mutex;

pub struct Node { pub reg: Reg, cur: Mutex<Creds>, pub bucket: String, pub userid: String }

fn hm(k: &[u8], d: &str) -> Vec<u8> { let mut m = Hmac::<Sha256>::new_from_slice(k).unwrap(); m.update(d.as_bytes()); m.finalize().into_bytes().to_vec() }
fn enc(s: &str, keep_slash: bool) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) || (keep_slash && b == b'/') { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// SigV4 query-string presign for S3. `key` is the object key ("" for the bucket itself).
pub fn presign_with(c: &Creds, bucket: &str, method: &str, key: &str, extra: &[(&str, &str)], expires: u64) -> String {
    let now = chrono::Utc::now();
    let amz = now.format("%Y%m%dT%H%M%SZ").to_string();
    let day = now.format("%Y%m%d").to_string();
    let host = format!("{bucket}.s3.{}.amazonaws.com", ssm::REGION);
    let scope = format!("{day}/{}/s3/aws4_request", ssm::REGION);
    let mut q: Vec<(String, String)> = vec![
        ("X-Amz-Algorithm".into(), "AWS4-HMAC-SHA256".into()),
        ("X-Amz-Credential".into(), format!("{}/{scope}", c.ak)),
        ("X-Amz-Date".into(), amz.clone()),
        ("X-Amz-Expires".into(), expires.to_string()),
        ("X-Amz-Security-Token".into(), c.token.clone()),
        ("X-Amz-SignedHeaders".into(), "host".into()),
    ];
    for (a, b) in extra { q.push((a.to_string(), b.to_string())); }
    q.sort();
    let cq = q.iter().map(|(a, b)| format!("{}={}", enc(a, false), enc(b, false))).collect::<Vec<_>>().join("&");
    let path = format!("/{}", enc(key, true));
    let creq = format!("{method}\n{path}\n{cq}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD");
    let sts = format!("AWS4-HMAC-SHA256\n{amz}\n{scope}\n{}", hex::encode(Sha256::digest(creq.as_bytes())));
    let k = hm(format!("AWS4{}", c.sk).as_bytes(), &day);
    let k = hm(&k, ssm::REGION); let k = hm(&k, "s3"); let k = hm(&k, "aws4_request");
    format!("https://{host}{path}?{cq}&X-Amz-Signature={}", hex::encode(hm(&k, &sts)))
}

impl Node {
    pub async fn start(bucket: String) -> R<Node> {
        let reg = ssm::load();
        let c = ssm::role_token(&reg).await?;
        let mut n = Node { reg, cur: Mutex::new(c), bucket, userid: String::new() };
        n.userid = n.whoami().await?.0;
        Ok(n)
    }
    pub async fn refresh_if_needed(&self) -> R<()> {
        let left = self.cur.lock().unwrap().expires - chrono::Utc::now().timestamp() as f64;
        if left < 900.0 { let c = ssm::role_token(&self.reg).await?; *self.cur.lock().unwrap() = c; }
        Ok(())
    }
    pub fn creds(&self) -> Creds { self.cur.lock().unwrap().clone() }
    pub fn cred_secs_left(&self) -> f64 { self.cur.lock().unwrap().expires - chrono::Utc::now().timestamp() as f64 }
    pub fn presign(&self, method: &str, name: &str, extra: &[(&str, &str)], expires: u64) -> String {
        presign_with(&self.creds(), &self.bucket, method, &format!("{}/{name}", self.userid), extra, expires)
    }
    /// STS GetCallerIdentity with the node's credentials: (aws:userid, arn)
    pub async fn whoami(&self) -> R<(String, String)> {
        let c = self.creds();
        let url = url::Url::parse("https://sts.us-east-1.amazonaws.com/").unwrap();
        let body = b"Action=GetCallerIdentity&Version=2011-06-15".to_vec();
        let h = crate::sign::sign("POST", &url, vec![("content-type".into(), "application/x-www-form-urlencoded".into())], &body, ssm::REGION, "sts", &c.ak, crate::sign::Key::Secret(&c.sk, Some(&c.token)));
        let mut rb = http().post(url.as_str()).body(body);
        for (k, v) in h { rb = rb.header(k, v); }
        let t = rb.send().await?.text().await?;
        let g = |tag: &str| t.split(&format!("<{tag}>")).nth(1).and_then(|s| s.split('<').next()).unwrap_or("").to_string();
        Ok((g("UserId"), g("Arn")))
    }
    pub async fn create_mpu(&self, name: &str) -> R<String> {
        let (st, t) = raw("POST", &self.presign("POST", name, &[("uploads", "")], 3600), None).await?;
        if st != 200 { return Err(format!("create mpu {st} {t}").into()); }
        Ok(t.split("<UploadId>").nth(1).unwrap().split('<').next().unwrap().to_string())
    }
    pub fn part_url(&self, name: &str, upload_id: &str, n: usize) -> String {
        self.presign("PUT", name, &[("partNumber", &n.to_string()), ("uploadId", upload_id)], 3600)
    }
    pub async fn complete_mpu(&self, name: &str, upload_id: &str, etags: &[String]) -> R<()> {
        let mut x = String::from("<CompleteMultipartUpload>");
        for (i, e) in etags.iter().enumerate() { x += &format!("<Part><PartNumber>{}</PartNumber><ETag>{}</ETag></Part>", i + 1, e); }
        x += "</CompleteMultipartUpload>";
        let (st, t) = raw("POST", &self.presign("POST", name, &[("uploadId", upload_id)], 3600), Some(x.into())).await?;
        if st != 200 || t.contains("<Error>") { return Err(format!("complete mpu {st} {t}").into()); }
        Ok(())
    }
    pub async fn abort_mpu(&self, name: &str, upload_id: &str) -> R<u16> { Ok(raw("DELETE", &self.presign("DELETE", name, &[("uploadId", upload_id)], 600), None).await?.0) }
}
