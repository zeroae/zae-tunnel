//! What the issuer keeps, in one DynamoDB table.
//!
//! `oauth-as` asks 20 methods of a store. This one holds each record as JSON under a
//! key that is a digest of what it is found by: no token is a key of the table, and a
//! client's id of any length, which reaches the store before anything has checked it,
//! makes a key of one length. What the library asks to be atomic is one conditional write or one transaction
//! here, and what has expired DynamoDB removes by its time to live. The library's own
//! conformance check holds all of it (`tests/store.rs`).
//!
//! The device authorization grant's five methods answer an error: the issuer offers no
//! device grant (spec #360, decision 33).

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
        transact_write_items::TransactWriteItemsError, update_item::UpdateItemError,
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

/// The table's key: one attribute, a string.
pub const KEY: &str = "pk";

/// The index that finds a family's tokens, by the attribute [`FAMILY`].
pub const FAMILIES: &str = "families";

/// The attribute that holds the family of a token, for [`FAMILIES`].
pub const FAMILY: &str = "family";

/// The attribute DynamoDB's time to live reads: when an item may go, in seconds since
/// the epoch.
pub const EXPIRES: &str = "expires";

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

/// The first whole second, since the epoch, at or after `time`: when DynamoDB's time to
/// live may remove what ends at `time`.
fn after(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_secs() + u64::from(since.subsec_nanos() > 0)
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

/// The record of an item whose life is not over. One with no end is not one that
/// [`Store::keep`] wrote, and is nothing.
fn alive<T: DeserializeOwned>(item: Option<Item>) -> Result<Option<T>, StorageError> {
    let Some(item) = item else { return Ok(None) };
    let ends = item.get(EXPIRES).and_then(|ends| ends.as_n().ok());
    let ends = ends.and_then(|ends| ends.parse::<u64>().ok());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    match ends {
        Some(ends) if now.as_secs() < ends => read(Some(item)),
        _ => Ok(None),
    }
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
        HashMap::from([(KEY.to_owned(), text(pk))])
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

    /// A record, which DynamoDB removes some time after `expires`, never before. The
    /// library checks the end of a code and of a refresh token it reads, so one read after
    /// its end and before DynamoDB has removed it is taken as gone. A record with no end
    /// stays.
    fn item(pk: String, data: String, expires: Option<SystemTime>) -> Item {
        let mut item = HashMap::from([(KEY.to_owned(), text(pk)), ("data".to_owned(), text(data))]);
        if let Some(expires) = expires {
            item.insert(EXPIRES.to_owned(), number(after(expires)));
        }
        item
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

    /// What [`Store::pin`] kept under `key`.
    pub async fn pinned<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, StorageError> {
        self.get(format!("pin#{}", digest(key))).await
    }

    /// Keeps `value` under `key` for good, unless a value is kept there already: answers
    /// the value that stands, which is the first kept.
    pub async fn pin<T: Serialize + DeserializeOwned>(
        &self,
        key: &str,
        value: T,
    ) -> Result<T, StorageError> {
        let pk = format!("pin#{}", digest(key));
        let item = Store::item(pk.clone(), json(&value)?, None);
        let put = self.dynamodb.put_item().table_name(&self.table);
        let put = put.set_item(Some(item));
        let put = put.condition_expression("attribute_not_exists(#key)");
        match put.expression_attribute_names("#key", KEY).send().await {
            Ok(_) => Ok(value),
            Err(SdkError::ServiceError(error))
                if matches!(
                    error.err(),
                    PutItemError::ConditionalCheckFailedException(_)
                ) =>
            {
                let kept = self.get(pk).await?;
                kept.ok_or_else(|| failed("a pin that was kept is gone"))
            }
            Err(error) => Err(failed(error)),
        }
    }

    /// Keeps `value` for `life`, found by `kind` and `key`. The key is kept as its digest.
    pub async fn keep<T: Serialize>(
        &self,
        kind: &str,
        key: &str,
        value: &T,
        life: Duration,
    ) -> Result<(), StorageError> {
        let pk = format!("{kind}#{}", digest(key));
        let ends = SystemTime::now() + life;
        self.put(Store::item(pk, json(value)?, Some(ends))).await
    }

    /// Takes what [`Store::keep`] kept, once: it is gone after, and nothing is found once
    /// its life is over, whether or not DynamoDB has removed it yet.
    pub async fn take_kept<T: DeserializeOwned>(
        &self,
        kind: &str,
        key: &str,
    ) -> Result<Option<T>, StorageError> {
        let pk = format!("{kind}#{}", digest(key));
        let deleted = self.dynamodb.delete_item().table_name(&self.table);
        let deleted = deleted.set_key(Some(self.key(pk)));
        let deleted = deleted.return_values(ReturnValue::AllOld).send().await;
        alive(deleted.map_err(failed)?.attributes)
    }

    /// What [`Store::keep`] kept, read and left where it is, while its life lasts.
    pub async fn kept<T: DeserializeOwned>(
        &self,
        kind: &str,
        key: &str,
    ) -> Result<Option<T>, StorageError> {
        let pk = format!("{kind}#{}", digest(key));
        let got = self.dynamodb.get_item().table_name(&self.table);
        let got = got.set_key(Some(self.key(pk))).consistent_read(true);
        alive(got.send().await.map_err(failed)?.item)
    }

    /// The record of an authorization code, read and left where it is.
    pub(crate) async fn authorization_code(
        &self,
        code: &str,
    ) -> Result<Option<AuthorizationCodeRecord>, StorageError> {
        self.get(format!("code#{}", digest(code))).await
    }

    /// Spends an authorization code that has not been exchanged. The record of one that
    /// has been stays: it is how a replay of the code is known.
    pub(crate) async fn spend_authorization_code(&self, code: &str) -> Result<(), StorageError> {
        let deleted = self.dynamodb.delete_item().table_name(&self.table);
        let deleted = deleted.set_key(Some(self.key(format!("code#{}", digest(code)))));
        let deleted = deleted.condition_expression("#state = :issued");
        let deleted = deleted.expression_attribute_names("#state", "state");
        let issued = text(json(&AuthorizationCodeState::Issued)?);
        let deleted = deleted.expression_attribute_values(":issued", issued);
        match deleted.send().await {
            Ok(_) => Ok(()),
            Err(SdkError::ServiceError(error))
                if matches!(
                    error.err(),
                    DeleteItemError::ConditionalCheckFailedException(_)
                ) =>
            {
                Ok(())
            }
            Err(error) => Err(failed(error)),
        }
    }

    /// The check that refuses a write a revocation covers: no barrier for its family. A
    /// family's id is never used again, so any barrier refuses it. There is no barrier for
    /// a client, since no client is ever deleted (`delete_client`).
    fn barriers(&self, family: Option<&str>) -> Vec<TransactWriteItem> {
        let check = |family: &str| {
            let check = ConditionCheck::builder()
                .table_name(&self.table)
                .key(KEY, text(format!("barrier#family#{family}")))
                .condition_expression("attribute_not_exists(#key)")
                .expression_attribute_names("#key", KEY);
            TransactWriteItem::builder()
                .condition_check(check.build().expect("a table, a key and a condition"))
                .build()
        };
        family.map(check).into_iter().collect()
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
        let mut item = Store::item(pk, json(token)?, Some(token.expires_at));
        if let Some(family) = &token.family_id {
            item.insert(FAMILY.to_owned(), text(family));
        }
        Ok(item)
    }

    fn refresh_item(record: &RefreshTokenRecord) -> Result<Item, StorageError> {
        let pk = format!("refresh#{}", digest(&record.refresh_token));
        let mut item = Store::item(pk, json(record)?, record.expires_at);
        item.insert(FAMILY.to_owned(), text(&record.family_id));
        Ok(item)
    }

    /// Records a revocation of a family. A second revocation never shortens the life of
    /// the first: what an earlier one was entitled to refuse stays refused.
    async fn barrier(&self, family: &str, window: RevocationWindow) -> Result<(), StorageError> {
        let update = self.dynamodb.update_item().table_name(&self.table);
        let update = update.set_key(Some(self.key(format!("barrier#family#{family}"))));
        let update = update.update_expression("SET #expires = :expires");
        let update =
            update.condition_expression("attribute_not_exists(#expires) OR #expires < :expires");
        let update = update.expression_attribute_names("#expires", EXPIRES);
        let until = number(after(window.until));
        match update
            .expression_attribute_values(":expires", until)
            .send()
            .await
        {
            Ok(_) => Ok(()),
            Err(SdkError::ServiceError(error))
                if matches!(
                    error.err(),
                    UpdateItemError::ConditionalCheckFailedException(_)
                ) =>
            {
                Ok(())
            }
            Err(error) => Err(failed(error)),
        }
    }
}

fn no_device_grant<T>() -> Result<T, StorageError> {
    Err(StorageError::new("the issuer offers no device grant"))
}

impl Storage for Store {
    async fn get_client(&self, client_id: &ClientId) -> Result<Option<Arc<Client>>, StorageError> {
        let client = self.get::<Client>(format!("client#{}", digest(client_id.as_str())));
        Ok(client.await?.map(Arc::new))
    }

    async fn put_client(&self, client: Client) -> Result<(), StorageError> {
        let pk = format!("client#{}", digest(client.client_id.as_str()));
        let mut item = self.key(pk);
        item.insert("data".to_owned(), text(json(&client)?));
        self.put(item).await
    }

    async fn compare_and_swap_client(
        &self,
        expected: &Client,
        updated: Client,
    ) -> Result<bool, StorageError> {
        let pk = format!("client#{}", digest(updated.client_id.as_str()));
        let mut item = self.key(pk);
        item.insert("data".to_owned(), text(json(&updated)?));
        let expected = (":expected", text(json(expected)?));
        self.put_if(item, "#data = :expected", ("#data", "data"), expected)
            .await
    }

    /// Only the library's management of a dynamic registration deletes a client, and the
    /// issuer offers no registration (spec #360, decision 33): a client it takes is one its
    /// operator lists, and leaves the list.
    async fn delete_client(&self, _: &ClientId, _: RevocationWindow) -> Result<bool, StorageError> {
        Err(StorageError::new("the issuer deletes no client"))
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
        let mut item = Store::item(pk, json(&record)?, Some(record.expires_at));
        item.insert("state".to_owned(), text(json(&record.state)?));
        self.put(item).await
    }

    async fn compare_and_swap_authorization_code(
        &self,
        expected: &AuthorizationCodeState,
        updated: AuthorizationCodeRecord,
    ) -> Result<bool, StorageError> {
        let pk = format!("code#{}", digest(&updated.code));
        let mut item = Store::item(pk, json(&updated)?, Some(updated.expires_at));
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
        let mut writes = self.barriers(token.family_id.as_deref());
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
        let mut writes = self.barriers(Some(&record.family_id));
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
        let mut writes = self.barriers(Some(&expected.family_id));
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
        self.barrier(family_id, window).await?;
        let mut removed = 0;
        let mut from = None;
        loop {
            let found = self.dynamodb.query().table_name(&self.table);
            let found = found.index_name(FAMILIES);
            let found = found.key_condition_expression("#family = :family");
            let found = found.expression_attribute_names("#family", FAMILY);
            let found = found.expression_attribute_values(":family", text(family_id));
            let found = found.set_exclusive_start_key(from).send().await;
            let found = found.map_err(failed)?;
            for item in found.items() {
                let Some(pk) = item.get(KEY).and_then(|pk| pk.as_s().ok()) else {
                    continue;
                };
                let deleted = self.dynamodb.delete_item().table_name(&self.table);
                let deleted = deleted.set_key(Some(self.key(pk.clone())));
                let deleted = deleted.condition_expression("attribute_exists(#key)");
                let deleted = deleted.expression_attribute_names("#key", KEY);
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
