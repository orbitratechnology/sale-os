//! Staff management (E05-T01, IAM-001/002). Owners create, update, deactivate, reactivate
//! and reset PINs; anyone signed in can change their own PIN.

use crate::audit::{self, AuditEntry};
use crate::auth::{PinHasher, blocking};
use crate::context::{AppError, CommandContext};
use crate::queries::StaffQueries;
use crate::records::StaffRecord;
use crate::{LocalStore, OutboxDraft, WriteSet};
use pos_domain::staff::{Pin, StaffCard, StaffError, name_key, validate_display_name};
use pos_domain::{Permission, Role, UserId};
use std::sync::Arc;

pub struct StaffService {
    pub store: Arc<dyn LocalStore>,
    pub staff: Arc<dyn StaffQueries>,
    pub hasher: Arc<dyn PinHasher>,
}

pub struct NewStaff {
    pub display_name: String,
    pub role: Role,
    pub pin: Pin,
}

impl StaffService {
    /// All staff for the management screen (deactivated included).
    pub async fn list(&self, ctx: &CommandContext) -> Result<Vec<StaffRecord>, AppError> {
        ctx.authorize(Permission::StaffManage)?;
        Ok(self.staff.all_staff().await?)
    }

    pub async fn create(&self, ctx: &CommandContext, input: NewStaff) -> Result<StaffRecord, AppError> {
        ctx.authorize(Permission::StaffManage)?;
        let name = validate_display_name(&input.display_name)?;
        self.ensure_name_free(&name, None).await?;
        let pin = input.pin;
        let pin_hash = blocking(self.hasher.clone(), move |h| h.hash(&pin)).await?;
        let now = ctx.now();
        let record = StaffRecord {
            user_id: UserId::generate(ctx.ids.as_ref()),
            business_id: ctx.register.business_id,
            display_name: name,
            role: input.role,
            pin_hash,
            card_hash: None,
            pin_updated_at: now,
            must_change_pin: false,
            active: true,
            version: 1,
            created_at: now,
            updated_at: now,
        };
        self.save(
            ctx,
            record.clone(),
            None,
            audit::STAFF_CREATED,
            serde_json::json!({ "role": input.role }),
        )
        .await?;
        Ok(record)
    }

    /// Renames and/or changes the role. `base_version` is the version the edit is based on.
    pub async fn update(
        &self,
        ctx: &CommandContext,
        user_id: UserId,
        base_version: u64,
        display_name: Option<String>,
        role: Option<Role>,
    ) -> Result<StaffRecord, AppError> {
        ctx.authorize(Permission::StaffManage)?;
        let mut record = self.load(user_id).await?;
        if let Some(name) = display_name {
            let name = validate_display_name(&name)?;
            self.ensure_name_free(&name, Some(user_id)).await?;
            record.display_name = name;
        }
        if let Some(role) = role {
            if record.role == Role::Owner && role != Role::Owner && record.active {
                self.ensure_another_owner(user_id).await?;
            }
            record.role = role;
        }
        self.bump(ctx, &mut record, base_version);
        let meta = serde_json::json!({ "role": record.role, "displayName": record.display_name });
        self.save(
            ctx,
            record.clone(),
            Some(base_version),
            audit::STAFF_UPDATED,
            meta,
        )
        .await?;
        Ok(record)
    }

    pub async fn deactivate(
        &self,
        ctx: &CommandContext,
        user_id: UserId,
        base_version: u64,
    ) -> Result<StaffRecord, AppError> {
        ctx.authorize(Permission::StaffManage)?;
        let mut record = self.load(user_id).await?;
        if record.role == Role::Owner && record.active {
            self.ensure_another_owner(user_id).await?;
        }
        record.active = false;
        self.bump(ctx, &mut record, base_version);
        self.save(
            ctx,
            record.clone(),
            Some(base_version),
            audit::STAFF_DEACTIVATED,
            serde_json::json!({}),
        )
        .await?;
        Ok(record)
    }

    /// Lets a deactivated staff member sign in again, with their role and PIN as they were.
    /// Owner only, like deactivating. Names are unique among active staff, so a name someone
    /// else took meanwhile is refused (rename first).
    pub async fn reactivate(
        &self,
        ctx: &CommandContext,
        user_id: UserId,
        base_version: u64,
    ) -> Result<StaffRecord, AppError> {
        ctx.authorize(Permission::StaffManage)?;
        let mut record = self.load(user_id).await?;
        if record.active {
            return Err(StaffError::AlreadyActive.into());
        }
        self.ensure_name_free(&record.display_name, Some(user_id)).await?;
        // Their card went to someone else meanwhile.
        if let Some(card) = &record.card_hash
            && self.card_holder(card, user_id).await?
        {
            record.card_hash = None;
        }
        record.active = true;
        self.bump(ctx, &mut record, base_version);
        self.save(
            ctx,
            record.clone(),
            Some(base_version),
            audit::STAFF_REACTIVATED,
            serde_json::json!({ "role": record.role }),
        )
        .await?;
        Ok(record)
    }

    /// Owner sets a temporary PIN; the staff member must choose a new one at next sign-in.
    pub async fn reset_pin(
        &self,
        ctx: &CommandContext,
        user_id: UserId,
        base_version: u64,
        pin: Pin,
    ) -> Result<StaffRecord, AppError> {
        ctx.authorize(Permission::StaffManage)?;
        let mut record = self.load(user_id).await?;
        record.pin_hash = blocking(self.hasher.clone(), move |h| h.hash(&pin)).await?;
        record.pin_updated_at = ctx.now();
        record.must_change_pin = true;
        self.bump(ctx, &mut record, base_version);
        self.save(
            ctx,
            record.clone(),
            Some(base_version),
            audit::STAFF_PIN_RESET,
            serde_json::json!({ "byOwner": true }),
        )
        .await?;
        Ok(record)
    }

    /// Gives someone a card, instead of the one they had, or takes it back (`None`).
    pub async fn set_card(
        &self,
        ctx: &CommandContext,
        user_id: UserId,
        base_version: u64,
        card: Option<StaffCard>,
    ) -> Result<StaffRecord, AppError> {
        ctx.authorize(Permission::StaffManage)?;
        let mut record = self.load(user_id).await?;
        let action = if card.is_some() {
            audit::STAFF_CARD_GIVEN
        } else {
            audit::STAFF_CARD_REMOVED
        };
        record.card_hash = match card {
            Some(card) => {
                let business = ctx.register.business_id;
                let hash = blocking(self.hasher.clone(), move |h| h.hash_card(&card, business)).await?;
                if self.card_holder(&hash, user_id).await? {
                    return Err(StaffError::CardTaken.into());
                }
                Some(hash)
            }
            None => None,
        };
        self.bump(ctx, &mut record, base_version);
        self.save(
            ctx,
            record.clone(),
            Some(base_version),
            action,
            serde_json::json!({}),
        )
        .await?;
        Ok(record)
    }

    /// Whether someone active other than `but` has this card.
    async fn card_holder(&self, hash: &str, but: UserId) -> Result<bool, AppError> {
        let staff = self.staff.active_staff().await?;
        Ok(staff
            .iter()
            .any(|s| s.user_id != but && s.card_hash.as_deref() == Some(hash)))
    }

    /// The signed-in user replaces their own PIN (required after an owner reset).
    pub async fn change_own_pin(
        &self,
        ctx: &CommandContext,
        current: Pin,
        new: Pin,
    ) -> Result<StaffRecord, AppError> {
        let actor = ctx.actor()?.clone();
        let mut record = self.load(actor.user_id).await?;
        if current == new {
            return Err(StaffError::SamePin.into());
        }
        let phc = record.pin_hash.clone();
        if !blocking(self.hasher.clone(), move |h| h.verify(&current, &phc)).await? {
            return Err(AppError::PinInvalid {
                remaining_attempts: 0,
            });
        }
        let base = record.version;
        record.pin_hash = blocking(self.hasher.clone(), move |h| h.hash(&new)).await?;
        record.pin_updated_at = ctx.now();
        record.must_change_pin = false;
        self.bump(ctx, &mut record, base);
        self.save(
            ctx,
            record.clone(),
            Some(base),
            audit::STAFF_PIN_RESET,
            serde_json::json!({ "byOwner": false }),
        )
        .await?;
        Ok(record)
    }

    async fn load(&self, user_id: UserId) -> Result<StaffRecord, AppError> {
        Ok(self.staff.staff(user_id).await?.ok_or(StaffError::NotFound)?)
    }

    async fn ensure_name_free(&self, name: &str, except: Option<UserId>) -> Result<(), AppError> {
        let key = name_key(name);
        let taken = self
            .staff
            .active_staff()
            .await?
            .iter()
            .any(|s| Some(s.user_id) != except && name_key(&s.display_name) == key);
        if taken {
            Err(StaffError::NameTaken.into())
        } else {
            Ok(())
        }
    }

    /// At least one *other* active owner must remain.
    async fn ensure_another_owner(&self, user_id: UserId) -> Result<(), AppError> {
        let others = self
            .staff
            .active_staff()
            .await?
            .iter()
            .filter(|s| s.role == Role::Owner && s.user_id != user_id)
            .count();
        if others == 0 {
            Err(StaffError::LastOwner.into())
        } else {
            Ok(())
        }
    }

    fn bump(&self, ctx: &CommandContext, record: &mut StaffRecord, base_version: u64) {
        record.version = base_version + 1;
        record.updated_at = ctx.now();
    }

    async fn save(
        &self,
        ctx: &CommandContext,
        record: StaffRecord,
        expected: Option<u64>,
        action: audit::AuditAction,
        metadata: serde_json::Value,
    ) -> Result<(), AppError> {
        let ids = ctx.ids.as_ref();
        let event = OutboxDraft::staff_upserted(ids, &record)?;
        let entry = AuditEntry::new(ids, action, "staff_user", record.user_id)
            .with_metadata(metadata)
            .linked_to(event.event_id);
        let set = WriteSet::builder(ctx.write_context())
            .put_staff(record, expected)
            .outbox(event)
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        Ok(())
    }
}
