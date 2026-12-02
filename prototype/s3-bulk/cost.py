#!/usr/bin/env python3
"""THROWAWAY. Cost per GB moved over S3, from the bulk price lists. usage: cost.py <dir with AmazonS3.json AWSDataTransfer.json AmazonCloudFront.json>
Lists are https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/<AmazonS3|AWSDataTransfer|AmazonCloudFront>/current/index.json (the global file; rows for us-east-1 / US)."""
import json, sys, os
d = sys.argv[1]
def terms(doc, sku): return next(iter(doc["terms"]["OnDemand"][sku].values()))["priceDimensions"]
def find(doc, pred): return [k for k, v in doc["products"].items() if pred(v["attributes"])]
s3 = json.load(open(f"{d}/AmazonS3.json")); dt = json.load(open(f"{d}/AWSDataTransfer.json")); cf = json.load(open(f"{d}/AmazonCloudFront.json"))
def price(doc, pred, tier=0):
    sk = find(doc, pred); assert sk, "no row"
    dims = sorted(terms(doc, sk[0]).values(), key=lambda x: float(x["beginRange"]))
    return float(dims[tier]["pricePerUnit"]["USD"])
P = {
 "s3_put_per_request": price(s3, lambda a: a.get("regionCode") == "us-east-1" and a.get("usagetype") == "Requests-Tier1"),
 "s3_get_per_request": price(s3, lambda a: a.get("regionCode") == "us-east-1" and a.get("usagetype") == "Requests-Tier2"),
 "s3_storage_per_gb_month": price(s3, lambda a: a.get("regionCode") == "us-east-1" and a.get("usagetype") == "TimedStorage-ByteHrs"),
 "internet_out_per_gb_first_10tb": price(dt, lambda a: a.get("fromRegionCode") == "us-east-1" and a.get("transferType") == "AWS Outbound"),
 "cloudfront_out_per_gb_first_10tb_us": price(cf, lambda a: a.get("usagetype") == "US-DataTransfer-Out-Bytes"),
 "cloudfront_to_origin_per_gb": price(cf, lambda a: a.get("usagetype") == "US-DataTransfer-Out-OBytes"),
 "cloudfront_https_request": price(cf, lambda a: a.get("usagetype") == "US-Requests-Tier2-HTTPS"),
}
P["s3_delete_per_request"] = 0.0  # no priced row; the S3 pricing page says DELETE and CANCEL requests are free
GB = 1e9
rows = []
def row(name, objs, mins):
    puts = objs + 2 if name.startswith("whole") else objs      # whole: + CreateMultipartUpload + CompleteMultipartUpload
    gets = objs
    req = puts * P["s3_put_per_request"] + gets * P["s3_get_per_request"]
    store = mins / 60 / 730 * P["s3_storage_per_gb_month"]
    out = P["internet_out_per_gb_first_10tb"]
    cf_dl = P["cloudfront_out_per_gb_first_10tb_us"] + objs * P["cloudfront_https_request"]  # S3 -> CloudFront transfer is not charged; origin GETs are in req
    cf_ul = P["cloudfront_to_origin_per_gb"]
    rows.append(dict(case=name, objects_per_gb=round(objs, 1), requests=req, storage=store, internet_out=out, total_direct=req + store + out,
                     total_via_cloudfront_download=req + store + cf_dl, total_via_cloudfront_upload_leg=req + store + out + cf_ul, cf_dl_only=cf_dl))
for c in (4, 8, 16): row(f"pipeline {c} MiB chunks, objects live ~1 s", GB / (c * 1048576), 1 / 60)
row("whole object, 8 MiB parts, lives 10 min", GB / (8 << 20), 10)
row("whole object, 16 MiB parts, lives 10 min", GB / (16 << 20), 10)
leftover = 1 * P["s3_storage_per_gb_month"] * 2 / 30.4   # an abandoned 1 GB: lifecycle removes it after 24-48 h (the "2 days" worst case)
print(json.dumps(P, indent=1)); 
print(f"| case | objects per GB | S3 requests | storage | transfer out to Internet | **total, direct** | total, download through CloudFront |")
print("|---|---|---|---|---|---|---|")
for r in rows: print(f"| {r['case']} | {r['objects_per_gb']} | ${r['requests']:.6f} | ${r['storage']:.7f} | ${r['internet_out']:.3f} | **${r['total_direct']:.4f}** | ${r['total_via_cloudfront_download']:.4f} |")
print(f"abandoned 1 GB kept 2 days by the lifecycle rule: ${leftover:.5f}")
json.dump({"prices": P, "rows": rows, "leftover_1gb_2days": leftover}, open("results/cost.json", "w"), indent=1)
