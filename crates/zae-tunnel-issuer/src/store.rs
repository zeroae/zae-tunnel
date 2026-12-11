//! PROTOTYPE (issue #352). What the issuer keeps, in one DynamoDB table.
//!
//! `oauth-as` asks 20 methods of a store. This one holds each record as JSON under a
//! key that is a digest of the secret it is found by, so no token is a key. What the
//! library asks to be atomic is one conditional write or one transaction here.
//!
//! Not built, because the proof exposes none of it: the device grant's five methods
//! answer an error, and deleting a client removes the client and records its barrier
//! but does not hunt down its tokens.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aws_sdk_dynamodb::{
    Client as DynamoDb,
    error::SdkError,
    operation::{
        delete_item::DeleteItemError, put_item::PutItemError,
        transact_write_items::TransactWriteItemsError,
    },
    types::{AttributeValue, ConditionCheck, Put, ReturnValue, TransactWriteItem},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use oauth_as::{
    AuthorizationCodeRecord, Client, ClientId, DeviceGrant, DeviceGrantState,
    authorization::AuthorizationCodeState,
    store::{RevocationWindow, Storage, StorageError, WriteOutcome},
    token::{IssuedToken, RefreshTokenRecord},
};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

/// The index that finds a family's tokens.
pub const FAMILIES: &str = "families";

/// How long a record with no end of its own is kept.
const LONGEST: Duration = Duration::from_hours(24 * 30);

/// The issuer's table.
#[derive(Clone)]
pub struct Store {
    dynamodb: DynamoDb,
    table: String,
}

type Item = HashMap<String, AttributeValue>;

fn failed(error: impl std::fmt::Debug) -> StorageError {
    // The SDK's errors name the operation and the table, and hold no item.
    StorageError::new(format!("{error:?}"))
}

fn digest(secret: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(secret.as_bytes()))
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn json<T: Serialize>(record: &T) -> Result<String, StorageError> {
    serde_json::to_string(record).map_err(failed)
}

fn text(value: impl Into<String>) -> AttributeValue {
    AttributeValue::S(value.into())
}

fn number(value: u64) -> AttributeValue {
    AttributeValue::N(value.to_string())
}

fn read<T: DeserializeOwned>(item: Option<Item>) -> Result<Option<T>, StorageError> {
    let Some(item) = item else { return Ok(None) };
    let data = item.get("data").and_then(|data| data.as_s().ok());
    let data = data.ok_or_else(|| StorageError::new("an item has no data"))?;
    serde_json::from_str(data).map(Some).map_err(failed)
}

impl Store {
    pub fn new(dynamodb: DynamoDb, table: impl Into<String>) -> Store {
        Store {
            dynamodb,
            table: table.into(),
        }
    }

    fn key(&self, pk: String) -> Item {
        HashMap::from([("pk".to_owned(), text(pk))])
    }

    async fn get<T: DeserializeOwned>(&self, pk: String) -> Result<Option<T>, StorageError> {
        let got = self.dynamodb.get_item().table_name(&self.table);
        let got = got.set_key(Some(self.key(pk))).consistent_read(true);
        read(got.send().await.map_err(failed)?.item)
    }

    async fn take<T: DeserializeOwned>(&self, pk: String) -> Result<Option<T>, StorageError> {
        let deleted = self.dynamodb.delete_item().table_name(&self.table);
        let deleted = deleted.set_key(Some(self.key(pk)));
        let deleted = deleted.return_values(ReturnValue::AllOld).send().await;
        read(deleted.map_err(failed)?.attributes)
    }

    async fn delete(&self, pk: String) -> Result<(), StorageError> {
        let deleted = self.dynamodb.delete_item().table_name(&self.table);
        let deleted = deleted.set_key(Some(self.key(pk))).send().await;
        deleted.map(drop).map_err(failed)
    }

    fn item(pk: String, data: String, expires: SystemTime) -> Item {
        HashMap::from([
            ("pk".to_owned(), text(pk)),
            ("data".to_owned(), text(data)),
            // DynamoDB removes it some time after this, and the library checks the
            // record's own expiry when it reads one.
            ("ttl".to_owned(), number(seconds(expires) + 3600)),
        ])
    }

    async fn put(&self, item: Item) -> Result<(), StorageError> {
        let put = self.dynamodb.put_item().table_name(&self.table);
        put.set_item(Some(item))
            .send()
            .await
            .map(drop)
            .map_err(failed)
    }

    /// Writes an item only where `condition` holds of the one it replaces, and says
    /// whether it wrote.
    async fn put_if(
        &self,
        item: Item,
        condition: &str,
        name: (&str, &str),
        value: (&str, AttributeValue),
    ) -> Result<bool, StorageError> {
        let put = self.dynamodb.put_item().table_name(&self.table);
        let put = put.set_item(Some(item)).condition_expression(condition);
        let put = put.expression_attribute_names(name.0, name.1);
        let put = put.expression_attribute_values(value.0, value.1);
        match put.send().await {
            Ok(_) => Ok(true),
            Err(SdkError::ServiceError(error))
                if matches!(
                    error.err(),
                    PutItemError::ConditionalCheckFailedException(_)
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(failed(error)),
        }
    }

    /// The checks that refuse a write a revocation covers: no barrier for the family,
    /// and none for the client that is as late as the grant.
    fn barriers(
        &self,
        client: &ClientId,
        family: Option<&str>,
        established: SystemTime,
    ) -> Vec<TransactWriteItem> {
        let check = |pk: String| {
            ConditionCheck::builder()
                .table_name(&self.table)
                .key("pk", text(pk))
        };
        let client = check(format!("barrier#client#{}", client.as_str()))
            .condition_expression("attribute_not_exists(pk) OR #recorded < :established")
            .expression_attribute_names("#recorded", "recorded")
            .expression_attribute_values(":established", number(seconds(established)));
        let family = family.map(|family| {
            check(format!("barrier#family#{family}"))
                .condition_expression("attribute_not_exists(pk)")
        });
        let built = |check: aws_sdk_dynamodb::types::builders::ConditionCheckBuilder| {
            TransactWriteItem::builder()
                .condition_check(check.build().expect("a table, a key and a condition"))
                .build()
        };
        std::iter::once(built(client))
            .chain(family.map(built))
            .collect()
    }

    fn write(&self, item: Item) -> TransactWriteItem {
        let put = Put::builder().table_name(&self.table).set_item(Some(item));
        TransactWriteItem::builder()
            .put(put.build().expect("a table and an item"))
            .build()
    }

    /// Makes every write or none, and says whether it made them. A condition that
    /// does not hold is `false`.
    async fn transact(&self, writes: Vec<TransactWriteItem>) -> Result<bool, StorageError> {
        let sent = self.dynamodb.transact_write_items();
        match sent.set_transact_items(Some(writes)).send().await {
            Ok(_) => Ok(true),
            Err(SdkError::ServiceError(error)) => match error.err() {
                TransactWriteItemsError::TransactionCanceledException(canceled)
                    if canceled
                        .cancellation_reasons()
                        .iter()
                        .any(|reason| reason.code() == Some("ConditionalCheckFailed")) =>
                {
                    Ok(false)
                }
                _ => Err(failed(error.err())),
            },
            Err(error) => Err(failed(error)),
        }
    }

    fn token_item(token: &IssuedToken) -> Result<Item, StorageError> {
        let pk = format!("token#{}", digest(&token.access_token));
        let mut item = Store::item(pk, json(token)?, token.expires_at);
        if let Some(family) = &token.family_id {
            item.insert("family".to_owned(), text(family));
        }
        Ok(item)
    }

    fn refresh_item(record: &RefreshTokenRecord) -> Result<Item, StorageError> {
        let pk = format!("refresh#{}", digest(&record.refresh_token));
        let expires = record
            .expires_at
            .unwrap_or(record.grant_established_at + LONGEST);
        let mut item = Store::item(pk, json(record)?, expires);
        item.insert("family".to_owned(), text(&record.family_id));
        Ok(item)
    }

    async fn barrier(&self, pk: String, window: RevocationWindow) -> Result<(), StorageError> {
        let mut item = self.key(pk);
        item.insert("recorded".to_owned(), number(seconds(window.recorded_at)));
        item.insert("ttl".to_owned(), number(seconds(window.until) + 3600));
        self.put(item).await
    }

    /// Something of ours, kept until it is taken or `life` has passed.
    pub async fn keep<T: Serialize>(
        &self,
        kind: &str,
        name: &str,
        record: &T,
        life: Duration,
    ) -> Result<(), StorageError> {
        let pk = format!("{kind}#{}", digest(name));
        let item = Store::item(pk, json(record)?, SystemTime::now() + life);
        self.put(item).await
    }

    /// Keeps something of ours unless something is kept under the name already, and
    /// says which is kept now.
    pub async fn keep_first<T: Serialize + DeserializeOwned>(
        &self,
        kind: &str,
        name: &str,
        record: T,
    ) -> Result<T, StorageError> {
        let pk = format!("{kind}#{}", digest(name));
        let mut item = self.key(pk.clone());
        item.insert("data".to_owned(), text(json(&record)?));
        let put = self.dynamodb.put_item().table_name(&self.table);
        let put = put.set_item(Some(item));
        match put
            .condition_expression("attribute_not_exists(pk)")
            .send()
            .await
        {
            Ok(_) => Ok(record),
            Err(SdkError::ServiceError(error))
                if matches!(
                    error.err(),
                    PutItemError::ConditionalCheckFailedException(_)
                ) =>
            {
                let kept = self.get(pk).await?;
                kept.ok_or_else(|| StorageError::new("what was kept is gone"))
            }
            Err(error) => Err(failed(error)),
        }
    }

    pub async fn kept<T: DeserializeOwned>(
        &self,
        kind: &str,
        name: &str,
    ) -> Result<Option<T>, StorageError> {
        self.get(format!("{kind}#{}", digest(name))).await
    }

    /// Removes something of ours and gives it, to one caller alone.
    pub async fn take_kept<T: DeserializeOwned>(
        &self,
        kind: &str,
        name: &str,
    ) -> Result<Option<T>, StorageError> {
        self.take(format!("{kind}#{}", digest(name))).await
    }
}

fn no_device_grant<T>() -> Result<T, StorageError> {
    Err(StorageError::new(
        "the device grant is no part of this prototype",
    ))
}

impl Storage for Store {
    async fn get_client(&self, client_id: &ClientId) -> Result<Option<Arc<Client>>, StorageError> {
        let client = self.get::<Client>(format!("client#{}", client_id.as_str()));
        Ok(client.await?.map(Arc::new))
    }

    async fn put_client(&self, client: Client) -> Result<(), StorageError> {
        let pk = format!("client#{}", client.client_id.as_str());
        let mut item = self.key(pk);
        item.insert("data".to_owned(), text(json(&client)?));
        self.put(item).await
    }

    async fn compare_and_swap_client(
        &self,
        expected: &Client,
        updated: Client,
    ) -> Result<bool, StorageError> {
        let pk = format!("client#{}", updated.client_id.as_str());
        let mut item = self.key(pk);
        item.insert("data".to_owned(), text(json(&updated)?));
        let expected = (":expected", text(json(expected)?));
        self.put_if(item, "#data = :expected", ("#data", "data"), expected)
            .await
    }

    async fn delete_client(
        &self,
        client_id: &ClientId,
        window: RevocationWindow,
    ) -> Result<bool, StorageError> {
        if client_id.as_str().is_empty() {
            return Err(StorageError::new("a revocation needs a client_id"));
        }
        let barrier = format!("barrier#client#{}", client_id.as_str());
        self.barrier(barrier, window).await?;
        let pk = format!("client#{}", client_id.as_str());
        Ok(self.take::<Client>(pk).await?.is_some())
    }

    async fn put_device_grant(&self, _: DeviceGrant) -> Result<(), StorageError> {
        no_device_grant()
    }

    async fn get_device_grant(&self, _: &str) -> Result<Option<DeviceGrant>, StorageError> {
        no_device_grant()
    }

    async fn find_device_grant_by_user_code(
        &self,
        _: &str,
    ) -> Result<Option<DeviceGrant>, StorageError> {
        no_device_grant()
    }

    async fn take_device_grant(&self, _: &str) -> Result<Option<DeviceGrant>, StorageError> {
        no_device_grant()
    }

    async fn compare_and_swap_device_grant(
        &self,
        _: &DeviceGrantState,
        _: DeviceGrant,
    ) -> Result<bool, StorageError> {
        no_device_grant()
    }

    async fn put_authorization_code(
        &self,
        record: AuthorizationCodeRecord,
    ) -> Result<(), StorageError> {
        let pk = format!("code#{}", digest(&record.code));
        let mut item = Store::item(pk, json(&record)?, record.expires_at);
        item.insert("state".to_owned(), text(json(&record.state)?));
        self.put(item).await
    }

    async fn compare_and_swap_authorization_code(
        &self,
        expected: &AuthorizationCodeState,
        updated: AuthorizationCodeRecord,
    ) -> Result<bool, StorageError> {
        let pk = format!("code#{}", digest(&updated.code));
        let mut item = Store::item(pk, json(&updated)?, updated.expires_at);
        item.insert("state".to_owned(), text(json(&updated.state)?));
        let expected = (":expected", text(json(expected)?));
        self.put_if(item, "#state = :expected", ("#state", "state"), expected)
            .await
    }

    async fn take_authorization_code(
        &self,
        code: &str,
    ) -> Result<Option<AuthorizationCodeRecord>, StorageError> {
        self.take(format!("code#{}", digest(code))).await
    }

    async fn put_token(&self, token: IssuedToken) -> Result<WriteOutcome, StorageError> {
        let family = token.family_id.as_deref();
        let mut writes = self.barriers(&token.client_id, family, token.grant_established_at);
        writes.push(self.write(Store::token_item(&token)?));
        Ok(match self.transact(writes).await? {
            true => WriteOutcome::Applied,
            false => WriteOutcome::RefusedRevoked,
        })
    }

    async fn get_token(
        &self,
        access_token: &str,
    ) -> Result<Option<Arc<IssuedToken>>, StorageError> {
        let token = self.get::<IssuedToken>(format!("token#{}", digest(access_token)));
        Ok(token.await?.map(Arc::new))
    }

    async fn delete_token(&self, access_token: &str) -> Result<(), StorageError> {
        self.delete(format!("token#{}", digest(access_token))).await
    }

    async fn put_refresh_token(
        &self,
        record: RefreshTokenRecord,
    ) -> Result<WriteOutcome, StorageError> {
        let established = record.grant_established_at;
        let mut writes = self.barriers(&record.client_id, Some(&record.family_id), established);
        writes.push(self.write(Store::refresh_item(&record)?));
        Ok(match self.transact(writes).await? {
            true => WriteOutcome::Applied,
            false => WriteOutcome::RefusedRevoked,
        })
    }

    async fn get_refresh_token(
        &self,
        refresh_token: &str,
    ) -> Result<Option<Arc<RefreshTokenRecord>>, StorageError> {
        let pk = format!("refresh#{}", digest(refresh_token));
        Ok(self.get::<RefreshTokenRecord>(pk).await?.map(Arc::new))
    }

    async fn rotate_refresh_token(
        &self,
        expected: &RefreshTokenRecord,
        spent: &RefreshTokenRecord,
        access: &IssuedToken,
        next: Option<&RefreshTokenRecord>,
    ) -> Result<bool, StorageError> {
        if spent.refresh_token != expected.refresh_token {
            return Err(StorageError::new("the spent record is another token's"));
        }
        let established = expected.grant_established_at;
        let mut writes = self.barriers(&expected.client_id, Some(&expected.family_id), established);
        // The spent record takes the place of the one the renewal read, and of no other.
        let put = Put::builder()
            .table_name(&self.table)
            .set_item(Some(Store::refresh_item(spent)?))
            .condition_expression("#data = :expected")
            .expression_attribute_names("#data", "data")
            .expression_attribute_values(":expected", text(json(expected)?));
        let put = put.build().expect("a table and an item");
        writes.push(TransactWriteItem::builder().put(put).build());
        writes.push(self.write(Store::token_item(access)?));
        if let Some(next) = next {
            writes.push(self.write(Store::refresh_item(next)?));
        }
        self.transact(writes).await
    }

    async fn take_refresh_token(
        &self,
        refresh_token: &str,
    ) -> Result<Option<RefreshTokenRecord>, StorageError> {
        self.take(format!("refresh#{}", digest(refresh_token)))
            .await
    }

    async fn revoke_token_family(
        &self,
        family_id: &str,
        window: RevocationWindow,
    ) -> Result<u64, StorageError> {
        if family_id.is_empty() {
            return Err(StorageError::new("a revocation needs a family_id"));
        }
        // The barrier first: a write that comes after it is refused, and what was
        // written before it is found below.
        self.barrier(format!("barrier#family#{family_id}"), window)
            .await?;
        let mut removed = 0;
        let mut from = None;
        loop {
            let found = self.dynamodb.query().table_name(&self.table);
            let found = found.index_name(FAMILIES);
            let found = found.key_condition_expression("#family = :family");
            let found = found.expression_attribute_names("#family", "family");
            let found = found.expression_attribute_values(":family", text(family_id));
            let found = found.set_exclusive_start_key(from).send().await;
            let found = found.map_err(failed)?;
            for item in found.items() {
                let Some(pk) = item.get("pk").and_then(|pk| pk.as_s().ok()) else {
                    continue;
                };
                let deleted = self.dynamodb.delete_item().table_name(&self.table);
                let deleted = deleted.set_key(Some(self.key(pk.clone())));
                let deleted = deleted.condition_expression("attribute_exists(pk)");
                match deleted.send().await {
                    Ok(_) => removed += 1,
                    Err(SdkError::ServiceError(error))
                        if matches!(
                            error.err(),
                            DeleteItemError::ConditionalCheckFailedException(_)
                        ) => {}
                    Err(error) => return Err(failed(error)),
                }
            }
            from = found.last_evaluated_key;
            if from.is_none() {
                return Ok(removed);
            }
        }
    }

    /// DynamoDB removes what has expired, by the table's time to live.
    async fn sweep_expired(&self, _: SystemTime) -> Result<u64, StorageError> {
        Ok(0)
    }
}
