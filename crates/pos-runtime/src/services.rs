//! `AppServices`: the process-wide container of ports and services (E01-T04). Every
//! operation is given it; nothing else holds database handles, clocks or the session.

use crate::ApiError;
use pos_application::approval::Approvals;
use pos_application::audit_log::AuditService;
use pos_application::auth::{Argon2PinHasher, AuthService, PinHasher};
use pos_application::cart::CartService;
use pos_application::cash::CashService;
use pos_application::catalog::CatalogService;
use pos_application::checkout::CheckoutService;
use pos_application::config::ConfigService;
use pos_application::context::{Actor, ApprovalToken, CommandContext};
use pos_application::export::ExportService;
use pos_application::import::ImportService;
use pos_application::labels::LabelService;
use pos_application::mode::ModeService;
use pos_application::printing::{DEFAULT_PRINT_TIMEOUT, PrintService};
use pos_application::queries::SetupQueries;
use pos_application::receipts::{ReceiptPdfService, ReceiptService};
use pos_application::reports::ReportService;
use pos_application::returns::ReturnService;
use pos_application::sales::SalesService;
use pos_application::settings::SettingsService;
use pos_application::setup::SetupService;
use pos_application::staff::StaffService;
use pos_application::stock::StockService;
use pos_domain::{ApprovalId, Clock, ErrorCode, IdGenerator, SystemClock, UuidV7Generator};
use pos_local_db::{DbOptions, LocalDb, SqliteStore};
use pos_observability::LogGuard;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;

pub struct AppServices {
    /// The local database, or why it could not be opened (shown by `app_info`).
    pub db: Result<LocalDb, ApiError>,
    /// The single write path (ADR-008). `None` when the database failed to open.
    pub store: Option<SqliteStore>,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    /// The app data directory (database, logs, virtual-printer captures).
    pub data_dir: PathBuf,
    /// The use cases. `None` when the database failed to open.
    app: Option<Services>,
    /// The signed-in staff member. Lives only in memory: a restart signs everyone out.
    session: RwLock<Option<Session>>,
    /// Asks where to save a file (the native dialog in the app; none in tests).
    pub(crate) file_dialog: Arc<dyn FileDialog>,
    /// The USB printers the app drives itself (Android).
    pub(crate) usb: Arc<crate::api::device::Usb>,
    /// The background push worker (E17-T03). `None` when the database failed to open.
    pub(crate) sync: Option<crate::sync_loop::SyncRunner>,
    /// The cloud this app links to (`POS_CLOUD_URL`), and the link wizard (E17-T08). `None`
    /// when no cloud is configured or the database failed to open.
    pub(crate) cloud: Option<Cloud>,
    /// Automatic backups (E19-T03). `None` when the database failed to open.
    pub(crate) backups: Option<Arc<crate::backups::Backups>>,
    /// The backup on closing was asked for.
    closing: std::sync::atomic::AtomicBool,
    /// What this till is in a shop with several (ADR-041).
    pub(crate) shop: crate::shop::Shop,
    /// Looks for the main till when it is not where it was; ends with this.
    finding: Option<tokio::task::AbortHandle>,
    /// The way to a phone's folders, also while the database does not open.
    pub(crate) phone: std::sync::OnceLock<Arc<dyn crate::PhoneFolder>>,
    /// The owner's drives on the web, also while the database does not open.
    pub(crate) drives: Arc<crate::drives::Drives>,
    /// The till's data is damaged: it did not open, or a check or a backup found it.
    damaged: Arc<std::sync::atomic::AtomicBool>,
    /// A till being brought back here from a backup.
    pub(crate) recovering: tokio::sync::Mutex<crate::api::recover::Recovering>,
    /// A setup file chosen for a new shop.
    pub(crate) setup_file: crate::api::setup_file::Chosen,
    pub(crate) hasher: Arc<dyn PinHasher>,
    /// Restarts the app (after a restore). Set by the app; does nothing in tests.
    pub(crate) restart: Arc<dyn Fn() + Send + Sync>,
    /// Where the database key is kept, and whether the data is encrypted (ADR-023).
    pub(crate) db_keys: Arc<dyn crate::db_key::DbKeyStore>,
    pub(crate) encryption: crate::db_key::Encryption,
    pub(crate) ui_version: Option<String>,
    _log: Option<LogGuard>,
}

/// Asks the user which file to open or where to save one. Rust opens the dialog and reads
/// or writes the file, so a screen never handles a path (docs/backlog/07 §1).
pub trait FileDialog: Send + Sync {
    /// Where to save: the chosen path, or `None` when the user cancels (or there is no dialog).
    fn ask(
        &self,
        suggested_name: &str,
        filter: (&str, &[&str]),
    ) -> tokio::sync::oneshot::Receiver<Option<PathBuf>>;

    /// The file asked for is written. A phone has no "save as", so there the answer to
    /// [`FileDialog::ask`] is a file of the app's own, and this hands it to the share sheet.
    fn saved(&self, path: &Path) {
        let _ = path;
    }

    /// Which folder, or `None` when the user cancels (or there is no dialog).
    fn folder(&self) -> tokio::sync::oneshot::Receiver<Option<PathBuf>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(None);
        rx
    }

    /// Which file to open, or `None` when the user cancels (or there is no dialog).
    fn open(&self, filter: (&str, &[&str])) -> tokio::sync::oneshot::Receiver<Option<PathBuf>> {
        let _ = filter;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(None);
        rx
    }
}

/// No dialog: every open and save is "cancelled". Used until the app wires the native one.
struct NoDialog;

impl FileDialog for NoDialog {
    fn ask(&self, _: &str, _: (&str, &[&str])) -> tokio::sync::oneshot::Receiver<Option<PathBuf>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = tx.send(None);
        rx
    }
}

pub(crate) struct Services {
    pub setup: SetupService,
    pub auth: AuthService,
    pub staff: StaffService,
    pub mode: ModeService,
    pub settings: SettingsService,
    pub config: ConfigService,
    pub shop_setup: pos_application::shop_setup::ShopSetupService,
    pub catalog: CatalogService,
    pub labels: LabelService,
    pub carts: Arc<CartService>,
    pub checkout: CheckoutService,
    pub receipts: ReceiptService,
    pub receipt_pdfs: ReceiptPdfService,
    pub returns: ReturnService,
    pub tax_invoices: pos_application::tax_invoice::TaxInvoiceService,
    pub sales: SalesService,
    pub cash: CashService,
    pub stock: StockService,
    pub reports: ReportService,
    /// What to order, on paper and as a file.
    pub ordering: pos_application::ordering::OrderingService,
    pub exports: ExportService,
    pub imports: ImportService,
    pub audit: AuditService,
    /// Sync conflicts (E18).
    pub conflicts: pos_application::conflict::ConflictService,
    pub backup_audit: pos_application::backups::BackupAudit,
    /// Prints on the configured receipt printer (Settings → Devices), or on the virtual
    /// printer (captures in `<app data>/virtual-printer/`) when none is set up.
    pub prints: PrintService,
    /// Tickets for the printers of the kitchen and the bar.
    pub kitchen: pos_application::kitchen::KitchenService,
    /// This till's printers, drawer, scanners and terminal (E20-T11, ADR-024).
    pub devices: pos_application::devices::DeviceService,
    /// Serial scanners, forwarded to the window as `scanner://scan` (E21-T04).
    pub scanners: Arc<crate::api::device::ScannerHub>,
    /// Status the receipt printer pushes, forwarded to the window as `printer://status`.
    pub printer_feed: Arc<crate::api::device::PrinterStatusFeed>,
    /// The card terminal's payment flow, when one is set up (E22-T02).
    pub payments: RwLock<Option<Arc<pos_application::payments::ProviderPaymentFlow>>>,
    pub queries: SqliteStore,
    /// Issued manager approvals waiting to be used (E05-T04).
    pub approvals: Arc<Approvals>,
}

/// Linking (E17-T08): the wizard's service, the keychain, and the owner's cloud sign-in
/// between `sync_link_start` and `sync_link_complete` (memory only).
pub(crate) struct Cloud {
    pub link: pos_application::link::LinkService,
    pub reports: pos_application::cloud_reports::CloudReportService,
    pub owner: tokio::sync::Mutex<Option<pos_application::link::OwnerSession>>,
    /// For the owner's calls about backups.
    pub client: pos_sync_http::CloudClient,
    /// A till being brought back from the cloud on this device.
    pub restoring: tokio::sync::Mutex<crate::api::restore::Restoring>,
}

/// A cloud to link to, and where this device's credentials for it are kept.
pub struct CloudAt {
    client: pos_sync_http::CloudClient,
    credentials: Arc<dyn pos_application::link::CredentialStore>,
}

impl CloudAt {
    pub fn new(
        url: &str,
        credentials: Arc<dyn pos_application::link::CredentialStore>,
    ) -> Result<Self, String> {
        let client = pos_sync_http::CloudClient::new(url, env!("CARGO_PKG_VERSION"))?;
        Ok(Self { client, credentials })
    }

    /// The shop's main till in place of a cloud.
    pub(crate) fn of(
        client: pos_sync_http::CloudClient,
        credentials: Arc<dyn pos_application::link::CredentialStore>,
    ) -> Self {
        Self { client, credentials }
    }

    /// The one this app was built for or is told to use, with the keychain.
    fn configured() -> Option<Self> {
        let url = std::env::var("POS_CLOUD_URL")
            .ok()
            // An installed app has no environment of its own: the address it was built for.
            .or_else(|| option_env!("POS_CLOUD_URL").map(str::to_owned))
            .filter(|u| !u.trim().is_empty())?;
        let keychain = Arc::new(pos_sync_http::KeychainCredentials::new("refresh-token"));
        Self::new(&url, keychain)
            .inspect_err(|e| tracing::error!(error = %e, "cloud client could not be created"))
            .ok()
    }
}

/// The unlocked session. Commands take the actor from here, never from arguments
/// (docs/backlog/07 §1.1).
#[derive(Clone, Debug)]
pub struct Session {
    pub actor: Actor,
    pub display_name: String,
    pub must_change_pin: bool,
}

impl Drop for AppServices {
    fn drop(&mut self) {
        if let Some(finding) = &self.finding {
            finding.abort();
        }
    }
}

/// Packs the events and receipts from before they were kept packed (ADR-045): a few at a time, so that
/// nobody waits for it, and none while the till starts. Once they are all packed it ends at once.
async fn pack_older(store: SqliteStore) {
    /// About 10 ms of work; a year of a busy shop takes an hour.
    const ROWS: u32 = 100;
    const BETWEEN: std::time::Duration = std::time::Duration::from_secs(1);
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    loop {
        match store.pack_older(ROWS).await {
            Ok(true) => tokio::time::sleep(BETWEEN).await,
            Ok(false) => break,
            Err(e) => {
                // A full disk, mostly. They can be read as they are: the next start goes on.
                tracing::warn!(error = %e, "older records are not packed");
                break;
            }
        }
    }
}

impl AppServices {
    /// Opens the database under `data_dir` and wires the production ports.
    pub async fn start(data_dir: &Path, log: Option<LogGuard>) -> Self {
        Self::start_with(
            data_dir,
            log,
            Arc::new(Argon2PinHasher::new()),
            Arc::new(crate::db_key::KeychainDbKey::new(data_dir)),
        )
        .await
    }

    /// The other tills of the shop send their sales to this one.
    pub fn leads(&self) -> bool {
        self.shop.main.is_some()
    }

    /// The version of the UI toolkit or web view, for the diagnostics bundle.
    pub fn with_ui_version(mut self, version: Option<String>) -> Self {
        self.ui_version = version;
        self
    }

    /// How the app restarts itself (after a restore).
    /// Where the user wants to save `name`, with the kind's extension when they left it out;
    /// `None` when they cancel. Call [`FileDialog::saved`] once the file is written.
    pub(crate) async fn save_where(&self, name: &str, kind: &str, extension: &str) -> Option<PathBuf> {
        let path = self
            .file_dialog
            .ask(name, (kind, &[extension]))
            .await
            .ok()
            .flatten()?;
        Some(if path.extension().is_some() {
            path
        } else {
            path.with_extension(extension)
        })
    }

    pub fn with_restart(mut self, restart: Arc<dyn Fn() + Send + Sync>) -> Self {
        self.restart = restart;
        self
    }

    /// Uses `dialog` to ask where files are saved (the app passes the native dialog).
    pub fn with_file_dialog(mut self, dialog: Arc<dyn FileDialog>) -> Self {
        self.file_dialog = dialog;
        self
    }

    /// Copies backups to folders that the system opens (phones and tablets).
    pub fn set_phone_folder(&self, folder: Arc<dyn crate::PhoneFolder>) {
        if let Some(backups) = &self.backups {
            backups.set_phone(folder.clone());
        }
        let _ = self.phone.set(folder);
    }

    /// What the places of backups do just now; cheap enough to ask every second.
    pub fn copies_now(&self) -> crate::CopiesNow {
        self.backups.as_ref().map(|b| b.under_way()).unwrap_or_default()
    }

    /// Looks once whether the main till has another address, among the neighbours of `own` (tests; the
    /// till does it by itself while the main till does not answer).
    pub async fn find_the_main_till(&self, own: &[std::net::Ipv4Addr]) -> Result<bool, String> {
        let (Ok(db), Some(cloud)) = (&self.db, &self.cloud) else {
            return Ok(false);
        };
        crate::shop::find(db, &cloud.client, own).await
    }

    /// Uses other companies' drives and another keychain for them (tests).
    pub fn use_drives(&self, apps: Vec<crate::drives::DriveApp>, keys: Arc<dyn crate::drives::DriveKeys>) {
        self.drives.use_these(apps, keys);
    }

    /// Prints on the USB printers of `bus` (Android, where the system has no printer driver).
    /// The first `bus` stays.
    pub fn set_usb(&self, bus: Arc<dyn crate::usb::UsbBus>) {
        self.usb.set(bus);
    }

    /// As [`AppServices::start`] with a chosen PIN hasher. Tests use cheap Argon2 parameters;
    /// the app always uses the production cost (ADR-013).
    pub async fn start_with_hasher(
        data_dir: &Path,
        log: Option<LogGuard>,
        hasher: Arc<dyn PinHasher>,
    ) -> Self {
        Self::start_with(data_dir, log, hasher, Arc::new(crate::db_key::NoDbKey)).await
    }

    /// As [`AppServices::start`] with a chosen PIN hasher and key store (tests use one in
    /// memory, or none for a plain database).
    pub async fn start_with(
        data_dir: &Path,
        log: Option<LogGuard>,
        hasher: Arc<dyn PinHasher>,
        db_keys: Arc<dyn crate::db_key::DbKeyStore>,
    ) -> Self {
        Self::start_on(data_dir, log, hasher, db_keys, CloudAt::configured()).await
    }

    /// As [`AppServices::start_with`] on a chosen cloud, or none (tests).
    pub async fn start_on(
        data_dir: &Path,
        log: Option<LogGuard>,
        hasher: Arc<dyn PinHasher>,
        db_keys: Arc<dyn crate::db_key::DbKeyStore>,
        cloud: Option<CloudAt>,
    ) -> Self {
        // One for each data folder: two tills on one computer are two tills.
        let account = format!("shop#{}", data_dir.display());
        let credentials = Arc::new(pos_sync_http::KeychainCredentials::new(&account));
        Self::start_in(data_dir, log, hasher, db_keys, cloud, credentials, false).await
    }

    /// As [`AppServices::start_on`], with where the main till's pass is kept (tests: in memory), and
    /// whether this computer alone is the shop's network (tests).
    pub async fn start_in(
        data_dir: &Path,
        log: Option<LogGuard>,
        hasher: Arc<dyn PinHasher>,
        db_keys: Arc<dyn crate::db_key::DbKeyStore>,
        cloud: Option<CloudAt>,
        shop_credentials: Arc<dyn pos_application::link::CredentialStore>,
        alone: bool,
    ) -> Self {
        let mut opts = DbOptions::in_dir(data_dir);
        let (key, encryption) = crate::db_key::key_for_start(db_keys.as_ref(), &opts.path).await;
        opts.key = key;
        let db = match LocalDb::open(&opts).await {
            Ok(db) => {
                if let Ok(Some(register)) = db.device_register_id().await {
                    pos_observability::set_context("register_id", register);
                }
                Ok(db)
            }
            Err(e) => {
                // A database failure must not crash the app silently: `app_info` reports it.
                tracing::error!(error = %e, "local database unavailable");
                Err(ApiError::from_error(&e))
            }
        };
        let damaged = Arc::new(std::sync::atomic::AtomicBool::new(
            db.as_ref().is_err_and(|e| e.code == ErrorCode::StoreCorrupt),
        ));
        let store = db.as_ref().ok().map(|db| SqliteStore::new(db.clone()));
        if let Some(s) = &store {
            // E11-T06: check the stock projection without delaying start-up (2 s at most).
            let (s, damaged) = (s.clone(), damaged.clone());
            tokio::spawn(async move {
                match s.startup_stock_check(std::time::Duration::from_secs(2)).await {
                    Ok(pos_local_db::StartupStockCheck::Healthy) => tracing::info!("stock balances verified"),
                    Ok(pos_local_db::StartupStockCheck::Drift(n)) => {
                        tracing::warn!(
                            balances = n,
                            "stock balances differ from their movements; rebuild from diagnostics"
                        )
                    }
                    Ok(pos_local_db::StartupStockCheck::IntegrityProblem(m)) => {
                        tracing::error!(problem = %m, "database quick_check failed; stock not verified");
                        damaged.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    Ok(pos_local_db::StartupStockCheck::Deferred) => {
                        tracing::info!("stock verify took longer than 2 s; run it from diagnostics")
                    }
                    Err(e) => tracing::warn!(error = %e, "stock verify failed"),
                }
            });
        }
        if let Some(s) = &store {
            tokio::spawn(pack_older(s.clone()));
        }
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7Generator);
        let usb = Arc::new(crate::api::device::Usb::default());
        let for_recovery = hasher.clone();
        let app = store.as_ref().map(|s| {
            let a = Arc::new(s.clone());
            let approvals = Arc::new(Approvals::default());
            // The scale (E20-T06): read by the cart service for weighed items, set up by devices.
            let scale = Arc::new(pos_application::scale::Scale::default());
            let carts = Arc::new(
                CartService::new(a.clone(), a.clone(), a.clone())
                    .with_stock(a.clone())
                    .with_scale(scale.clone())
                    .with_kitchen(a.clone()),
            );
            let virtual_printer = Arc::new(pos_device_virtual::printer::VirtualPrinter::new(
                data_dir.join("virtual-printer"),
            ));
            let driver = Arc::new(crate::api::device::HwDriver { usb: usb.clone() });
            // The virtual printer stands in until a real one is set up; it has no drawer.
            let printer = Arc::new(pos_application::devices::SwitchablePrinter::new(
                pos_application::devices::PrinterHandle {
                    printer: virtual_printer,
                    drawer: None,
                    drawer_pin: pos_device_ports::DrawerPin::Pin2,
                },
            ));
            Services {
                setup: SetupService {
                    store: a.clone(),
                    setup: a.clone(),
                    hasher: hasher.clone(),
                    clock: clock.clone(),
                    ids: ids.clone(),
                },
                auth: AuthService {
                    store: a.clone(),
                    staff: a.clone(),
                    hasher: hasher.clone(),
                    approvals: approvals.clone(),
                },
                config: ConfigService {
                    store: a.clone(),
                    config: a.clone(),
                },
                shop_setup: pos_application::shop_setup::ShopSetupService {
                    config: a.clone(),
                    settings: a.clone(),
                    catalog: a.clone(),
                },
                settings: SettingsService {
                    store: a.clone(),
                    settings: a.clone(),
                },
                mode: ModeService {
                    store: a.clone(),
                    staff: a.clone(),
                    hasher: hasher.clone(),
                    setup: a.clone(),
                    carts: a.clone(),
                    cash: a.clone(),
                },
                staff: StaffService {
                    store: a.clone(),
                    staff: a.clone(),
                    hasher,
                },
                catalog: CatalogService {
                    store: a.clone(),
                    catalog: a.clone(),
                },
                labels: LabelService {
                    store: a.clone(),
                    labels: a.clone(),
                    catalog: a.clone(),
                    carts: a.clone(),
                    setup: a.clone(),
                    receipts: a.clone(),
                    printer: printer.clone(),
                },
                carts: carts.clone(),
                checkout: CheckoutService {
                    carts,
                    store: a.clone(),
                    setup: a.clone(),
                    stock: a.clone(),
                    receipts: a.clone(),
                },
                receipts: ReceiptService {
                    receipts: a.clone(),
                    printer: Some(printer.clone()),
                },
                receipt_pdfs: ReceiptPdfService {
                    receipts: a.clone(),
                    cash: a.clone(),
                    store: a.clone(),
                },
                sales: SalesService {
                    store: a.clone(),
                    sales: a.clone(),
                },
                reports: ReportService { reports: a.clone() },
                ordering: pos_application::ordering::OrderingService {
                    store: a.clone(),
                    reports: ReportService { reports: a.clone() },
                    pricing: a.clone(),
                    receipts: a.clone(),
                    printer: printer.clone(),
                },
                audit: AuditService {
                    audit: a.clone(),
                    pricing: a.clone(),
                },
                imports: ImportService {
                    store: a.clone(),
                    imports: a.clone(),
                    catalog: a.clone(),
                    config: a.clone(),
                    setup: a.clone(),
                },
                exports: ExportService {
                    store: a.clone(),
                    exports: a.clone(),
                    reports: a.clone(),
                },
                stock: StockService {
                    store: a.clone(),
                    carts: a.clone(),
                    stock: a.clone(),
                },
                cash: CashService {
                    store: a.clone(),
                    cash: a.clone(),
                    receipts: a.clone(),
                    setup: a.clone(),
                    pricing: a.clone(),
                },
                returns: ReturnService {
                    store: a.clone(),
                    returns: a.clone(),
                    setup: a.clone(),
                    receipts: a.clone(),
                    pricing: a.clone(),
                },
                tax_invoices: pos_application::tax_invoice::TaxInvoiceService {
                    store: a.clone(),
                    receipts: a.clone(),
                    sales: a.clone(),
                    pricing: a.clone(),
                    printer: Some(printer.clone()),
                },
                prints: PrintService {
                    store: a.clone(),
                    prints: a.clone(),
                    receipts: a.clone(),
                    printer: printer.clone(),
                    timeout: DEFAULT_PRINT_TIMEOUT,
                },
                kitchen: pos_application::kitchen::KitchenService {
                    store: a.clone(),
                    kitchen: a.clone(),
                    driver: driver.clone(),
                    main: printer.clone(),
                    timeout: DEFAULT_PRINT_TIMEOUT,
                    open: std::sync::Mutex::default(),
                    printing: tokio::sync::Mutex::default(),
                },
                devices: pos_application::devices::DeviceService {
                    store: a.clone(),
                    devices: a,
                    driver,
                    printer,
                    display: Arc::new(pos_application::customer_display::CustomerDisplay::default()),
                    scale,
                },
                scanners: Arc::new(crate::api::device::ScannerHub::default()),
                printer_feed: Arc::new(crate::api::device::PrinterStatusFeed::default()),
                payments: RwLock::new(None),
                conflicts: pos_application::conflict::ConflictService {
                    store: Arc::new(s.clone()),
                    conflicts: Arc::new(s.clone()),
                },
                backup_audit: pos_application::backups::BackupAudit {
                    store: Arc::new(s.clone()),
                },
                queries: s.clone(),
                approvals,
            }
        });
        // A shop with several tills and no cloud: its main till is the cloud to this one.
        let shop = match db.as_ref() {
            Ok(db) => crate::shop::Shop::start(db, data_dir, db_keys.as_ref(), shop_credentials, alone).await,
            Err(_) => crate::shop::Shop {
                known: None,
                main: None,
                problem: None,
                credentials: shop_credentials,
                alone,
            },
        };
        let in_a_shop = shop.known.is_some();
        let cloud = if in_a_shop { shop.at() } else { cloud };
        let mut finding = None;
        // The cloud, when one is configured: one session (and keychain entry) for this app.
        let mut copies = None;
        let (sync, cloud) = match (store.as_ref(), cloud) {
            (Some(s), Some(CloudAt { client, credentials })) => {
                let session = Arc::new(pos_sync_http::DeviceSession::new(
                    client.clone(),
                    credentials.clone(),
                ));
                // A copy on the main till's disk is no safer than one here; each till has its places.
                if !in_a_shop {
                    copies = Some(crate::cloud_backups::CloudCopies::new(session.clone()));
                }
                if in_a_shop {
                    crate::shop::hear_of_a_return(&session, s.db());
                }
                let runner = crate::sync_loop::SyncRunner::start(
                    s.clone(),
                    session.clone(),
                    clock.clone(),
                    Some(credentials.clone()),
                    if in_a_shop {
                        crate::sync_loop::Pace::near()
                    } else {
                        crate::sync_loop::Pace::far()
                    },
                );
                if in_a_shop && shop.main.is_none() && !alone {
                    let retry = runner.retrying();
                    finding = Some(crate::shop::keep_finding(s.db().clone(), client.clone(), retry));
                }
                let reports = pos_application::cloud_reports::CloudReportService {
                    transport: session.clone(),
                    sync: Arc::new(s.clone()),
                    cache: Arc::new(s.clone()),
                    clock: clock.clone(),
                };
                let link = pos_application::link::LinkService {
                    account: Arc::new(client.clone()),
                    credentials,
                    store: Arc::new(s.clone()),
                    local: Arc::new(s.clone()),
                    transport: session.clone(),
                    seed: session,
                    app_version: env!("CARGO_PKG_VERSION").into(),
                };
                (
                    Some(runner),
                    Some(Cloud {
                        link,
                        reports,
                        owner: tokio::sync::Mutex::new(None),
                        client,
                        restoring: tokio::sync::Mutex::default(),
                    }),
                )
            }
            (Some(s), None) => (
                Some(crate::sync_loop::SyncRunner::start(
                    s.clone(),
                    Arc::new(crate::sync_loop::NotLinked),
                    clock.clone(),
                    None,
                    crate::sync_loop::Pace::far(),
                )),
                None,
            ),
            (None, _) => (None, None),
        };
        // E19-T03: hourly (when something changed), daily and on shutdown.
        let drives = crate::drives::Drives::new(data_dir);
        let backups = db.as_ref().ok().map(|db| {
            let b =
                crate::backups::Backups::new(db.clone(), data_dir, copies, drives.clone(), damaged.clone());
            if let Some(main) = &shop.main {
                b.of_the_shop(main.clone());
            }
            b.start(db_keys.clone());
            b
        });
        let services = Self {
            db,
            store,
            clock,
            ids,
            data_dir: data_dir.to_path_buf(),
            sync,
            cloud,
            app,
            session: RwLock::new(None),
            file_dialog: Arc::new(NoDialog),
            usb,
            backups,
            shop,
            finding,
            closing: std::sync::atomic::AtomicBool::new(false),
            phone: std::sync::OnceLock::new(),
            drives,
            damaged,
            recovering: tokio::sync::Mutex::default(),
            setup_file: tokio::sync::Mutex::default(),
            hasher: for_recovery,
            restart: Arc::new(|| tracing::warn!("restart requested; no app to restart")),
            db_keys,
            encryption,
            ui_version: None,
            _log: log,
        };
        // Put the stored printer, scanners and terminal to work (never fatal).
        services.devices_changed().await;
        services
    }

    /// Whether the till's data is damaged. It may still sell; it should be repaired soon
    /// ([`crate::api::recover`]).
    pub fn damaged(&self) -> bool {
        self.damaged.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Something found the data damaged.
    pub fn mark_damaged(&self) {
        self.damaged.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// What is wrong with the backups, if anything. What exactly is the owner's to read
    /// (`backup_status`).
    pub fn backup_notice(&self) -> Option<crate::BackupNotice> {
        self.backups.as_ref().and_then(|b| b.notice())
    }

    /// What follows a new recovery key once the till has started with it (tests; the till does it by
    /// itself a minute after it started).
    pub async fn settle_keys(&self) {
        if let Some(b) = &self.backups {
            b.settle_keys(self.db_keys.as_ref()).await;
        }
    }

    /// One round of what the backups do by themselves every few minutes (tests).
    pub async fn look_after_backups(&self, now: pos_domain::Timestamp) -> Result<(), ApiError> {
        if let Some(b) = &self.backups {
            b.look(now.as_millis())
                .await
                .map_err(|e| ApiError::from_error(&e))?;
            b.tend_drives(now.as_millis()).await;
        }
        Ok(())
    }

    /// Sends a backup to the cloud if one is due or was cut off, without waiting for the next look.
    pub async fn send_backup_now(&self) {
        if let Some(backups) = &self.backups {
            backups.send_when_due().await;
        }
    }

    /// The backup made each time the app closes normally (E19-T03). Never fatal, and made once
    /// however many ways the app hears that it closes.
    pub async fn shutdown_backup(&self) {
        let Some(backups) = &self.backups else { return };
        if self.closing.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        match backups.make(pos_local_db::backup::BackupKind::Shutdown).await {
            Ok(b) => tracing::info!(file = %b.id, "shutdown backup written"),
            Err(e) => tracing::warn!(error = %e, "shutdown backup failed"),
        }
    }

    /// After start-up and after any device change: activates the receipt printer, restarts
    /// serial scanners and rebuilds the card terminal's payment flow from storage.
    pub(crate) async fn devices_changed(&self) {
        let Ok(app) = self.app() else { return };
        let Ok(Some(register)) = app.queries.register_context().await else {
            return;
        };
        if let Err(e) = app.devices.activate(register.register_id).await {
            tracing::warn!(problem = %e, "receipt printer not activated; using the virtual printer");
        }
        app.printer_feed.follow(app.devices.printer.clone());
        self.refresh_shop_name().await;
        if let Err(e) = app.devices.activate_display(register.register_id).await {
            tracing::warn!(problem = %e, "customer display not activated");
        }
        if let Err(e) = app.devices.activate_scale(register.register_id).await {
            tracing::warn!(problem = %e, "scale not activated");
        }
        let devices = match pos_application::devices::DeviceQueries::devices(
            &app.queries,
            register.register_id,
        )
        .await
        {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(error = %e.0, "devices could not be read");
                return;
            }
        };
        app.scanners.restart(&devices).await;
        let terminal = devices.iter().find(|d| {
            d.kind == pos_application::records::DeviceKind::PaymentTerminal && d.enabled && d.role == "main"
        });
        let port: Option<Arc<dyn pos_device_ports::PaymentPort>> = match terminal
            .and_then(|t| t.config.get("provider"))
            .and_then(|p| p.as_str())
        {
            Some("sandbox") => Some(Arc::new(crate::api::device::SandboxTerminal(
                pos_device_virtual::payment::MockPaymentProvider::new(),
            ))),
            _ => None,
        };
        let a = Arc::new(app.queries.clone());
        *app.payments.write().await = port.map(|port| {
            Arc::new(pos_application::payments::ProviderPaymentFlow {
                store: a.clone(),
                payments: a.clone(),
                carts: a.clone(),
                setup: a.clone(),
                port,
                timeout: pos_application::payments::DEFAULT_PAYMENT_TIMEOUT,
            })
        });
    }

    /// The customer display's welcome line names the shop.
    pub(crate) async fn refresh_shop_name(&self) {
        let Ok(app) = self.app() else { return };
        if let Ok(Some(ws)) = app.queries.workspace_summary().await {
            app.devices.display.set_shop(&ws.business_name);
        }
    }

    /// Receivers for serial-scanner scans and health (forwarded to the window by the shell).
    pub fn scanner_events(
        &self,
    ) -> Option<(
        tokio::sync::broadcast::Receiver<crate::api::device::SerialScanDto>,
        tokio::sync::broadcast::Receiver<crate::api::device::ScannerHealthDto>,
    )> {
        let app = self.app().ok()?;
        Some((app.scanners.scans.subscribe(), app.scanners.health.subscribe()))
    }

    /// Receiver for the status the receipt printer pushes (forwarded to the window).
    pub fn printer_events(
        &self,
    ) -> Option<tokio::sync::broadcast::Receiver<crate::api::device::PrinterStatusDto>> {
        Some(self.app().ok()?.printer_feed.events.subscribe())
    }

    /// The card terminal's payment flow, when one is set up.
    pub(crate) async fn payment_flow(&self) -> Option<Arc<pos_application::payments::ProviderPaymentFlow>> {
        self.app().ok()?.payments.read().await.clone()
    }

    /// Whether this till is in sandbox (practice) mode.
    pub(crate) async fn in_sandbox(&self) -> Result<bool, ApiError> {
        use pos_application::queries::SetupQueries;
        let identity = self
            .app()?
            .queries
            .device_identity()
            .await
            .map_err(|e| ApiError::from_error(&pos_application::context::AppError::from(e)))?;
        Ok(!matches!(
            identity.map(|d| d.mode),
            Some(pos_application::records::RegisterMode::Live)
        ))
    }

    /// The use cases, or the database error when it could not be opened.
    pub(crate) fn app(&self) -> Result<&Services, ApiError> {
        match (&self.app, &self.db) {
            (Some(app), _) => Ok(app),
            (None, Err(e)) => Err(e.clone()),
            (None, Ok(_)) => Err(ApiError::internal("services not started")),
        }
    }

    pub(crate) async fn session(&self) -> Option<Session> {
        self.session.read().await.clone()
    }

    pub(crate) async fn set_session(&self, session: Option<Session>) {
        *self.session.write().await = session;
    }

    /// The context for a command on this register, with the signed-in actor if there is one.
    /// Services refuse with `SESSION_LOCKED` when they need an actor and there is none.
    /// Before setup there is no register, and so nothing to act on.
    pub(crate) async fn context(&self) -> Result<CommandContext, ApiError> {
        let app = self.app()?;
        let register = app
            .queries
            .register_context()
            .await
            .map_err(|e| ApiError::from_error(&pos_application::context::AppError::from(e)))?
            .ok_or_else(|| {
                ApiError::coded(
                    ErrorCode::SessionLocked,
                    "setup has not been completed on this computer",
                )
            })?;
        Ok(CommandContext {
            register,
            actor: self.session().await.map(|s| s.actor),
            clock: self.clock.clone(),
            ids: self.ids.clone(),
            approval: None,
        })
    }

    /// As [`AppServices::context`], with the approval the caller presented. The token is
    /// taken from the registry now, so it can only ever be used once; hand it back with
    /// [`AppServices::settle`].
    pub(crate) async fn context_with_approval(
        &self,
        token: Option<ApprovalId>,
    ) -> Result<(CommandContext, Option<ApprovalToken>), ApiError> {
        let mut ctx = self.context().await?;
        let token = match token {
            Some(id) => Some(
                self.app()?
                    .approvals
                    .take(id, ctx.now())
                    .map_err(|e| ApiError::from_app(&e))?,
            ),
            None => None,
        };
        ctx.approval = token.clone();
        Ok((ctx, token))
    }

    /// After the command: a token whose command failed is put back for a retry (it still
    /// expires on time); a used one is gone for good.
    pub(crate) fn settle<T>(&self, token: Option<ApprovalToken>, result: &Result<T, ApiError>) {
        if let (Some(t), Err(_), Ok(app)) = (token, result, self.app()) {
            app.approvals.restore(t);
        }
    }
}
