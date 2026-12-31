//! A phone or tablet joins a main till, and is none: its system stops an app that nobody looks at.

use pos_application::link::{NewCloudBusiness, Registered};
use pos_sync::shop::JoinCode;
use pos_sync_http::shop::MainTill;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const POSSIBLE: bool = false;
pub const OWN: &str = "main-till.sqlite";

/// There is none.
pub enum Main {}

pub struct Itself {
    pub business: Uuid,
    pub register_id: Uuid,
    pub name: String,
    pub code: String,
    pub location: Uuid,
    pub installation: Uuid,
}

impl Main {
    pub async fn start(
        _: &Path,
        _: Option<String>,
        _: bool,
        _: bool,
        _: Option<u16>,
    ) -> Result<Self, String> {
        Err("a phone or tablet cannot be the main till".into())
    }
    pub fn here(&self) -> MainTill {
        match *self {}
    }
    pub fn epoch(&self) -> String {
        match *self {}
    }
    pub async fn make(&self, _: &NewCloudBusiness) -> Result<(), String> {
        match *self {}
    }
    pub fn admit_itself(&self, _: Itself) -> Result<Registered, String> {
        match *self {}
    }
    pub fn invite(&self, _: bool) -> Result<(JoinCode, i64), String> {
        match *self {}
    }
    pub fn invited(&self) -> Option<(JoinCode, i64)> {
        match *self {}
    }
    pub fn take_back(&self) {
        match *self {}
    }
    pub fn tills(&self) -> Result<Vec<super::Till>, String> {
        match *self {}
    }
    pub async fn stop(self) {
        match self {}
    }
    pub fn has(&self, _: Uuid, _: u64) -> Result<(u64, Option<Uuid>), String> {
        match *self {}
    }
    pub fn send_away(&self, _: Uuid) -> Result<bool, String> {
        match *self {}
    }
    pub fn copy_to(&self, _: &Path) -> Result<Vec<PathBuf>, String> {
        match *self {}
    }
}
