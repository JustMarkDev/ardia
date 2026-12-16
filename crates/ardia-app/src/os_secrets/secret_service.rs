use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use oo7::dbus::{Collection, Item, Service, ServiceError};
use oo7::{Secret, XDG_SCHEMA_ATTRIBUTE};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schema {
    pub name: &'static str,
    pub label: &'static str,
}

pub const CONNECTED_ACCOUNTS: Schema = Schema {
    name: "dev.ardia.linux.ConnectedAccount",
    label: "Ardia Connected Accounts",
};

pub const SYNC_KEY: Schema = Schema {
    name: "dev.ardia.linux.SyncKey",
    label: "Ardia Sync Key",
};

pub const ACCOUNT_ATTRIBUTE: &str = "account";
pub const MAX_SECRET_BYTES: usize = 256 * 1024;
const PROMPT_WAIT: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    NoService(String),
    Locked,
    TooLarge,
    Lost(String),
    Failed(String),
}

impl Failure {
    pub fn message(&self) -> String {
        match self {
            Failure::NoService(_) => "No Secret Service is running, so Ardia can't keep secrets. Start GNOME Keyring, KWallet or another Secret Service, then try again.".into(),
            Failure::Locked => "The keyring stayed locked. Unlock it, then try again.".into(),
            Failure::TooLarge => "The keyring holds a secret too large for Ardia to read.".into(),
            Failure::Lost(detail) => {
                format!("The keyring dropped Ardia's connection, so try again: {detail}")
            }
            Failure::Failed(detail) => format!("The keyring refused: {detail}"),
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::NoService(detail) => write!(f, "{} ({detail})", self.message()),
            _ => f.write_str(&self.message()),
        }
    }
}

fn service_missing(error: &oo7::zbus::Error) -> bool {
    match error {
        oo7::zbus::Error::MethodError(name, _, _) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
        ),
        oo7::zbus::Error::FDO(fdo) => matches!(
            **fdo,
            oo7::zbus::fdo::Error::ServiceUnknown(_) | oo7::zbus::fdo::Error::NameHasNoOwner(_)
        ),
        _ => false,
    }
}

fn absent(error: &oo7::zbus::Error) -> bool {
    match error {
        oo7::zbus::Error::Address(_) => true,
        oo7::zbus::Error::InputOutput(io) => matches!(
            io.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
        ),
        other => service_missing(other),
    }
}

pub fn connect_failure(error: oo7::dbus::Error) -> Failure {
    let missing = match &error {
        oo7::dbus::Error::ZBus(inner) => absent(inner),
        oo7::dbus::Error::Service(ServiceError::ZBus(inner)) => absent(inner),
        _ => false,
    };
    if missing {
        Failure::NoService(error.to_string())
    } else {
        Failure::Failed(error.to_string())
    }
}

fn lost(error: &oo7::zbus::Error) -> bool {
    match error {
        oo7::zbus::Error::InputOutput(io) => io.kind() != std::io::ErrorKind::TimedOut,
        oo7::zbus::Error::MethodError(name, _, _) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.NoReply"
                | "org.freedesktop.DBus.Error.Disconnected"
                | "org.freedesktop.DBus.Error.UnknownObject"
                | "org.freedesktop.Secret.Error.NoSession"
        ),
        oo7::zbus::Error::FDO(fdo) => matches!(
            **fdo,
            oo7::zbus::fdo::Error::NoReply(_)
                | oo7::zbus::fdo::Error::Disconnected(_)
                | oo7::zbus::fdo::Error::UnknownObject(_)
        ),
        _ => false,
    }
}

pub fn failure_of(error: oo7::dbus::Error) -> Failure {
    match &error {
        oo7::dbus::Error::Dismissed | oo7::dbus::Error::Service(ServiceError::IsLocked(_)) => {
            Failure::Locked
        }
        oo7::dbus::Error::ZBus(inner) | oo7::dbus::Error::Service(ServiceError::ZBus(inner))
            if service_missing(inner) =>
        {
            Failure::NoService(error.to_string())
        }
        oo7::dbus::Error::Service(ServiceError::NoSession(_)) => Failure::Lost(error.to_string()),
        oo7::dbus::Error::ZBus(inner) | oo7::dbus::Error::Service(ServiceError::ZBus(inner))
            if lost(inner) =>
        {
            Failure::Lost(error.to_string())
        }
        _ => Failure::Failed(error.to_string()),
    }
}

pub fn run<T>(work: impl Future<Output = Result<T, Failure>>) -> Result<T, Failure> {
    async_io::block_on(futures_lite::future::or(work, async {
        async_io::Timer::after(PROMPT_WAIT).await;
        Err(Failure::Locked)
    }))
}

pub fn account_attributes<'a>(schema: &Schema, account: &'a str) -> [(&'static str, &'a str); 2] {
    [
        (XDG_SCHEMA_ATTRIBUTE, schema.name),
        (ACCOUNT_ATTRIBUTE, account),
    ]
}

type SharedService = futures::lock::Mutex<Option<Arc<Service>>>;

static SHARED_SERVICE: SharedService = futures::lock::Mutex::new(None);

static RETIRED_SERVICES: std::sync::Mutex<Vec<Arc<Service>>> = std::sync::Mutex::new(Vec::new());

async fn shared_service(cache: &SharedService) -> Result<(Arc<Service>, bool), Failure> {
    let mut shared = cache.lock().await;
    if let Some(service) = shared.as_ref() {
        return Ok((Arc::clone(service), true));
    }
    let service = Arc::new(Service::new().await.map_err(connect_failure)?);
    *shared = Some(Arc::clone(&service));
    Ok((service, false))
}

async fn forget(cache: &SharedService, service: &Arc<Service>) {
    let mut shared = cache.lock().await;
    if shared
        .as_ref()
        .is_some_and(|kept| Arc::ptr_eq(kept, service))
    {
        *shared = None;
        RETIRED_SERVICES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Arc::clone(service));
    }
}

#[cfg(test)]
async fn connect() -> Result<Arc<Service>, Failure> {
    shared_service(&SHARED_SERVICE)
        .await
        .map(|(service, _)| service)
}

fn session_may_be_stale(failure: &Failure) -> bool {
    matches!(failure, Failure::Lost(_) | Failure::NoService(_))
}

async fn with_service_in<T, Work, Answer>(cache: &SharedService, work: Work) -> Result<T, Failure>
where
    Work: Fn(Arc<Service>) -> Answer,
    Answer: Future<Output = Result<T, Failure>>,
{
    let (service, reused) = shared_service(cache).await?;
    match work(Arc::clone(&service)).await {
        Err(failure) if session_may_be_stale(&failure) => {
            forget(cache, &service).await;
            if !reused {
                return Err(failure);
            }
            let (fresh, _) = shared_service(cache).await?;
            let retried = work(Arc::clone(&fresh)).await;
            if retried.as_ref().is_err_and(session_may_be_stale) {
                forget(cache, &fresh).await;
            }
            retried
        }
        answered => answered,
    }
}

async fn with_service<T, Work, Answer>(work: Work) -> Result<T, Failure>
where
    Work: Fn(Arc<Service>) -> Answer,
    Answer: Future<Output = Result<T, Failure>>,
{
    with_service_in(&SHARED_SERVICE, work).await
}

async fn collections(service: &Service) -> Result<Vec<Collection>, Failure> {
    let default = service
        .with_alias(Service::DEFAULT_COLLECTION)
        .await
        .map_err(failure_of)?;
    let mut all = service.collections().await.map_err(failure_of)?;
    if let Some(default) = default {
        all.retain(|collection| collection.path() != default.path());
        all.insert(0, default);
    }
    Ok(all)
}

async fn matching(
    service: &Service,
    attributes: &impl oo7::AsAttributes,
) -> Result<Vec<Item>, Failure> {
    let mut found = Vec::new();
    for collection in collections(service).await? {
        found.extend(
            collection
                .search_items(attributes)
                .await
                .map_err(failure_of)?,
        );
    }
    Ok(found)
}

async fn secret_of(item: &Item) -> Result<Zeroizing<Vec<u8>>, Failure> {
    if item.is_locked().await.map_err(failure_of)? {
        item.unlock(None).await.map_err(failure_of)?;
    }
    let secret = {
        use futures::FutureExt;
        std::panic::AssertUnwindSafe(item.secret())
            .catch_unwind()
            .await
            .map_err(|_| Failure::Failed("the keyring sent a malformed secret".into()))?
            .map_err(failure_of)?
    };
    if secret.as_bytes().len() > MAX_SECRET_BYTES {
        return Err(Failure::TooLarge);
    }
    Ok(Zeroizing::new(secret.as_bytes().to_vec()))
}

pub async fn find(
    attributes: &impl oo7::AsAttributes,
) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
    with_service(|service| async move {
        match matching(&service, attributes).await?.first() {
            Some(item) => secret_of(item).await.map(Some),
            None => Ok(None),
        }
    })
    .await
}

pub fn lookup(schema: &Schema, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
    run(find(&account_attributes(schema, account)))
}

pub fn store(schema: &Schema, account: &str, secret: &[u8]) -> Result<(), Failure> {
    if secret.len() > MAX_SECRET_BYTES {
        return Err(Failure::TooLarge);
    }
    let attributes = account_attributes(schema, account);
    run(with_service(|service| async move {
        let collection = service.default_collection().await.map_err(failure_of)?;
        if collection.is_locked().await.map_err(failure_of)? {
            collection.unlock(None).await.map_err(failure_of)?;
        }
        let value = match std::str::from_utf8(secret) {
            Ok(text) => Secret::text(text),
            Err(_) => Secret::blob(secret),
        };
        let kept = collection
            .create_item(schema.label, &attributes, value, true, None)
            .await
            .map_err(failure_of)?;
        match matching(&service, &attributes).await {
            Ok(found) => {
                for stale in found.iter().filter(|stale| stale.path() != kept.path()) {
                    if let Err(problem) = stale.delete(None).await {
                        log::warn!("[secrets] an older copy stayed in the keyring: {problem}");
                    }
                }
            }
            Err(problem) => log::warn!("[secrets] older copies weren't looked for: {problem}"),
        }
        Ok(())
    }))
}

pub fn clear(schema: &Schema, account: &str) -> Result<(), Failure> {
    let attributes = account_attributes(schema, account);
    run(with_service(|service| async move {
        for item in matching(&service, &attributes).await? {
            if item.is_locked().await.map_err(failure_of)? {
                item.unlock(None).await.map_err(failure_of)?;
            }
            item.delete(None).await.map_err(failure_of)?;
        }
        Ok(())
    }))
}

pub mod chromium {
    use zeroize::Zeroizing;

    use super::{Failure, XDG_SCHEMA_ATTRIBUTE, find, run};

    pub const SCHEMA_V2: &str = "chrome_libsecret_os_crypt_password_v2";
    pub const SCHEMA_V1: &str = "chrome_libsecret_os_crypt_password";

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct SafeStorage {
        pub application: &'static str,
        pub product: &'static str,
    }

    pub fn safe_storage(browser_id: &str) -> Option<SafeStorage> {
        const ENTRIES: [(&str, &str, &str); 7] = [
            ("chromium", "chromium", "Chromium"),
            ("chrome", "chrome", "Chrome"),
            ("brave", "brave", "Brave"),
            ("edge", "microsoft-edge", "Microsoft Edge"),
            ("vivaldi", "vivaldi", "Vivaldi"),
            ("opera", "opera", "Opera"),
            ("helium", "chromium", "Chromium"),
        ];
        ENTRIES
            .iter()
            .find(|(prefix, _, _)| browser_id.starts_with(prefix))
            .map(|(_, application, product)| SafeStorage {
                application,
                product,
            })
    }

    pub fn with_kwallet_fallback(
        secret_service: Result<Option<Zeroizing<Vec<u8>>>, Failure>,
        kwallet: impl FnOnce() -> Result<Option<Zeroizing<Vec<u8>>>, Failure>,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        match secret_service {
            Ok(Some(secret)) => Ok(Some(secret)),
            Ok(None) => match kwallet() {
                Err(Failure::NoService(_)) => Ok(None),
                other => other,
            },
            Err(Failure::NoService(detail)) => match kwallet() {
                Err(Failure::NoService(_)) => Err(Failure::NoService(detail)),
                other => other,
            },
            Err(other) => Err(other),
        }
    }

    pub fn keyring_secret(storage: SafeStorage) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        let secret_service = run(async {
            for schema in [Some(SCHEMA_V2), Some(SCHEMA_V1), None] {
                let mut attributes = vec![("application", storage.application)];
                if let Some(schema) = schema {
                    attributes.push((XDG_SCHEMA_ATTRIBUTE, schema));
                }
                if let Some(secret) = find(&attributes).await? {
                    return Ok(Some(secret));
                }
            }
            Ok(None)
        });
        with_kwallet_fallback(secret_service, || super::kwallet::read(storage))
    }
}

mod kwallet {
    use oo7::zbus;
    use zeroize::Zeroizing;

    use super::chromium::SafeStorage;
    use super::{Failure, MAX_SECRET_BYTES, run};

    const APP_ID: &str = "Ardia";
    const DAEMONS: [(&str, &str); 2] = [
        ("org.kde.kwalletd6", "/modules/kwalletd6"),
        ("org.kde.kwalletd5", "/modules/kwalletd5"),
    ];
    const INTERFACE: &str = "org.kde.KWallet";

    fn failed(error: zbus::Error) -> Failure {
        match &error {
            zbus::Error::MethodError(name, _, _)
                if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown"
                    || name.as_str() == "org.freedesktop.DBus.Error.NameHasNoOwner" =>
            {
                Failure::NoService(name.to_string())
            }
            _ => Failure::Failed(error.to_string()),
        }
    }

    pub fn read(storage: SafeStorage) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        run(async {
            let connection = zbus::Connection::session()
                .await
                .map_err(|error| Failure::NoService(error.to_string()))?;
            let mut answered = false;
            for (name, path) in DAEMONS {
                let proxy = zbus::Proxy::new(&connection, name, path, INTERFACE)
                    .await
                    .map_err(failed)?;
                let wallet: String = match proxy.call("networkWallet", &()).await {
                    Ok(wallet) => wallet,
                    Err(error) => match failed(error) {
                        Failure::NoService(_) => continue,
                        other => return Err(other),
                    },
                };
                answered = true;
                let folder = format!("{} Keys", storage.product);
                let key = format!("{} Safe Storage", storage.product);
                let missing: bool = proxy
                    .call(
                        "keyDoesNotExist",
                        &(wallet.as_str(), folder.as_str(), key.as_str()),
                    )
                    .await
                    .map_err(failed)?;
                if missing {
                    continue;
                }
                let handle: i32 = proxy
                    .call("open", &(wallet.as_str(), 0i64, APP_ID))
                    .await
                    .map_err(failed)?;
                if handle < 0 {
                    return Err(Failure::Locked);
                }
                let read = entry(&proxy, handle, storage).await;
                let _: Result<i32, _> = proxy.call("close", &(handle, false, APP_ID)).await;
                return read;
            }
            if answered {
                Ok(None)
            } else {
                Err(Failure::NoService("no KWallet daemon".into()))
            }
        })
    }

    async fn entry(
        proxy: &zbus::Proxy<'_>,
        handle: i32,
        storage: SafeStorage,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        let folder = format!("{} Keys", storage.product);
        let key = format!("{} Safe Storage", storage.product);
        let present: bool = proxy
            .call("hasEntry", &(handle, folder.as_str(), key.as_str(), APP_ID))
            .await
            .map_err(failed)?;
        if !present {
            return Ok(None);
        }
        let password: String = proxy
            .call(
                "readPassword",
                &(handle, folder.as_str(), key.as_str(), APP_ID),
            )
            .await
            .map_err(failed)?;
        let password = Zeroizing::new(password);
        if password.is_empty() || password.len() > MAX_SECRET_BYTES {
            return Err(Failure::Failed(
                "KWallet holds an empty or oversized Safe Storage key".into(),
            ));
        }
        Ok(Some(Zeroizing::new(password.as_bytes().to_vec())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique(name: &str) -> String {
        format!("{name}-{}", uuid::Uuid::new_v4().simple())
    }

    #[test]
    fn a_secret_round_trips_through_the_running_secret_service() {
        let account = unique("roundtrip");
        assert_eq!(lookup(&CONNECTED_ACCOUNTS, &account), Ok(None));
        store(&CONNECTED_ACCOUNTS, &account, b"first").unwrap();
        store(&CONNECTED_ACCOUNTS, &account, b"second").unwrap();
        assert_eq!(
            lookup(&CONNECTED_ACCOUNTS, &account)
                .unwrap()
                .as_deref()
                .map(Vec::as_slice),
            Some(&b"second"[..])
        );
        assert_eq!(lookup(&SYNC_KEY, &account), Ok(None));
        clear(&CONNECTED_ACCOUNTS, &account).unwrap();
        assert_eq!(lookup(&CONNECTED_ACCOUNTS, &account), Ok(None));
        clear(&CONNECTED_ACCOUNTS, &account).unwrap();
    }

    #[test]
    fn items_carry_the_attributes_libsecret_matches() {
        let account = unique("libsecret");
        store(&SYNC_KEY, &account, b"0a0b").unwrap();
        let found = run(async {
            let service = connect().await?;
            let items = matching(
                &service,
                &[
                    ("xdg:schema", "dev.ardia.linux.SyncKey"),
                    ("account", account.as_str()),
                ],
            )
            .await?;
            assert_eq!(items.len(), 1);
            let attributes = items[0].attributes().await.map_err(failure_of)?;
            let label = items[0].label().await.map_err(failure_of)?;
            let secret = items[0].secret().await.map_err(failure_of)?;
            Ok((attributes, label, secret))
        })
        .unwrap();
        assert_eq!(found.0.get("account"), Some(&account));
        assert_eq!(found.1, "Ardia Sync Key");
        assert_eq!(found.2.content_type(), oo7::ContentType::Text);
        assert_eq!(found.2.as_bytes(), b"0a0b");
        clear(&SYNC_KEY, &account).unwrap();
    }

    #[test]
    fn a_chromium_keyring_item_is_found_by_its_application() {
        let application: &'static str = Box::leak(unique("ardia-test-app").into_boxed_str());
        let product: &'static str = Box::leak(unique("Ardia Test").into_boxed_str());
        let storage = chromium::SafeStorage {
            application,
            product,
        };
        assert_eq!(chromium::keyring_secret(storage), Ok(None));
        let password = unique("chromium-password");
        run(async {
            let service = connect().await?;
            let collection = service.default_collection().await.map_err(failure_of)?;
            collection
                .create_item(
                    "Ardia Test Safe Storage",
                    &[
                        ("application", application),
                        ("xdg:schema", chromium::SCHEMA_V2),
                    ],
                    Secret::text(&password),
                    false,
                    None,
                )
                .await
                .map_err(failure_of)?;
            Ok(())
        })
        .unwrap();
        let found = chromium::keyring_secret(storage).unwrap().unwrap();
        assert_eq!(found.as_slice(), password.as_bytes());
        run(async {
            let service = connect().await?;
            for item in matching(&service, &[("application", application)]).await? {
                item.delete(None).await.map_err(failure_of)?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(chromium::keyring_secret(storage), Ok(None));
    }

    #[test]
    fn every_call_in_a_process_shares_one_secret_service_session() {
        let account = unique("shared");
        let before = run(connect()).unwrap();
        store(&CONNECTED_ACCOUNTS, &account, b"kept").unwrap();
        assert!(lookup(&CONNECTED_ACCOUNTS, &account).unwrap().is_some());
        clear(&CONNECTED_ACCOUNTS, &account).unwrap();
        assert!(Arc::ptr_eq(&before, &run(connect()).unwrap()));
    }

    #[test]
    fn a_failure_on_a_reused_session_is_retried_once_on_a_fresh_session() {
        let cache = SharedService::new(None);
        let primed =
            run(async { shared_service(&cache).await.map(|(service, _)| service) }).unwrap();
        let sessions = std::sync::Mutex::new(Vec::new());
        let answer = run(with_service_in(&cache, |service| {
            let attempt = {
                let mut seen = sessions.lock().unwrap();
                seen.push(service);
                seen.len()
            };
            async move {
                match attempt {
                    1 => Err(Failure::Lost("the keyring restarted".into())),
                    _ => Ok(attempt),
                }
            }
        }));
        assert_eq!(answer, Ok(2));
        let sessions = sessions.into_inner().unwrap();
        assert!(Arc::ptr_eq(&sessions[0], &primed));
        assert!(!Arc::ptr_eq(&sessions[1], &primed));
        let kept = run(async { shared_service(&cache).await }).unwrap();
        assert!(kept.1);
        assert!(Arc::ptr_eq(&kept.0, &sessions[1]));
    }

    #[test]
    fn a_forgotten_session_stays_open_so_its_close_never_reaches_a_restarted_keyring() {
        let cache = SharedService::new(None);
        let session =
            run(async { shared_service(&cache).await.map(|(service, _)| service) }).unwrap();
        run(async {
            forget(&cache, &session).await;
            Ok(())
        })
        .unwrap();
        assert!(cache.try_lock().unwrap().is_none());
        assert!(
            RETIRED_SERVICES
                .lock()
                .unwrap()
                .iter()
                .any(|retired| Arc::ptr_eq(retired, &session))
        );
    }

    #[test]
    fn only_a_lost_connection_on_a_reused_session_is_retried() {
        let cache = SharedService::new(None);
        let attempts = std::sync::atomic::AtomicUsize::new(0);
        let answer = |failure: Failure| {
            let attempts = &attempts;
            let cache = &cache;
            run(with_service_in(cache, move |_| {
                attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let failure = failure.clone();
                async move { Err::<(), _>(failure) }
            }))
        };
        let counted = || attempts.swap(0, std::sync::atomic::Ordering::SeqCst);
        let lost = Failure::Lost("gone".into());
        assert_eq!(answer(lost.clone()), Err(lost.clone()));
        assert_eq!(counted(), 1);
        assert!(cache.try_lock().unwrap().is_none());
        assert_eq!(answer(Failure::Locked), Err(Failure::Locked));
        assert_eq!(counted(), 1);
        let kept = cache.try_lock().unwrap().clone().unwrap();
        let refused = Failure::Failed("refused".into());
        assert_eq!(answer(refused.clone()), Err(refused));
        assert_eq!(counted(), 1);
        assert_eq!(answer(Failure::TooLarge), Err(Failure::TooLarge));
        assert_eq!(counted(), 1);
        assert!(Arc::ptr_eq(
            &kept,
            cache.try_lock().unwrap().as_ref().unwrap()
        ));
        assert_eq!(answer(lost.clone()), Err(lost));
        assert_eq!(counted(), 2);
        assert!(cache.try_lock().unwrap().is_none());
    }

    fn method_error(name: &str) -> oo7::zbus::Error {
        let call = oo7::zbus::Message::method_call("/org/freedesktop/secrets", "ReadAlias")
            .unwrap()
            .build(&("default",))
            .unwrap();
        let reply = oo7::zbus::Message::error(&call.header(), name)
            .unwrap()
            .build(&("the name has no owner",))
            .unwrap();
        oo7::zbus::Error::from(reply)
    }

    #[test]
    fn a_secret_service_gone_from_the_bus_is_missing_however_oo7_wraps_it() {
        for name in [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NameHasNoOwner",
        ] {
            let direct = oo7::dbus::Error::ZBus(method_error(name));
            let wrapped = oo7::dbus::Error::Service(ServiceError::ZBus(method_error(name)));
            assert!(
                matches!(failure_of(direct), Failure::NoService(_)),
                "{name}"
            );
            assert!(
                matches!(failure_of(wrapped), Failure::NoService(_)),
                "{name}"
            );
            assert!(matches!(
                connect_failure(oo7::dbus::Error::Service(ServiceError::ZBus(method_error(
                    name
                )))),
                Failure::NoService(_)
            ));
        }
        let fdo = |error| {
            oo7::dbus::Error::Service(ServiceError::ZBus(oo7::zbus::Error::FDO(Box::new(error))))
        };
        assert!(matches!(
            failure_of(fdo(oo7::zbus::fdo::Error::ServiceUnknown("gone".into()))),
            Failure::NoService(_)
        ));
        assert!(matches!(
            failure_of(fdo(oo7::zbus::fdo::Error::NameHasNoOwner("gone".into()))),
            Failure::NoService(_)
        ));
        assert!(session_may_be_stale(&failure_of(
            oo7::dbus::Error::Service(ServiceError::ZBus(method_error(
                "org.freedesktop.DBus.Error.ServiceUnknown"
            )))
        )));
        assert!(matches!(
            failure_of(oo7::dbus::Error::Service(ServiceError::ZBus(method_error(
                "org.freedesktop.DBus.Error.AccessDenied"
            )))),
            Failure::Failed(_)
        ));
        assert!(matches!(
            failure_of(oo7::dbus::Error::Service(ServiceError::ZBus(method_error(
                "org.freedesktop.DBus.Error.NoReply"
            )))),
            Failure::Lost(_)
        ));
    }

    #[test]
    fn a_dropped_connection_or_session_is_lost_but_a_timeout_is_not() {
        use oo7::zbus;
        let io = |kind| {
            oo7::dbus::Error::ZBus(zbus::Error::InputOutput(Arc::new(std::io::Error::from(
                kind,
            ))))
        };
        let fdo = |error| oo7::dbus::Error::ZBus(zbus::Error::FDO(Box::new(error)));
        let is_lost = |error| matches!(failure_of(error), Failure::Lost(_));
        assert!(is_lost(io(std::io::ErrorKind::BrokenPipe)));
        assert!(is_lost(fdo(zbus::fdo::Error::NoReply("gone".into()))));
        assert!(is_lost(fdo(zbus::fdo::Error::Disconnected("gone".into()))));
        assert!(is_lost(oo7::dbus::Error::Service(ServiceError::NoSession(
            "/org/freedesktop/secrets/session/s1".into()
        ))));
        assert!(is_lost(oo7::dbus::Error::Service(ServiceError::ZBus(
            zbus::Error::InputOutput(Arc::new(std::io::Error::from(
                std::io::ErrorKind::ConnectionReset
            )))
        ))));
        assert!(matches!(
            failure_of(io(std::io::ErrorKind::TimedOut)),
            Failure::Failed(_)
        ));
        assert!(matches!(
            failure_of(fdo(zbus::fdo::Error::TimedOut("slow".into()))),
            Failure::Failed(_)
        ));
        assert!(matches!(
            failure_of(oo7::dbus::Error::Deleted),
            Failure::Failed(_)
        ));
        assert_eq!(
            failure_of(oo7::dbus::Error::Service(ServiceError::IsLocked(
                "login".into()
            ))),
            Failure::Locked
        );
        assert!(Failure::Lost("gone".into()).message().contains("try again"));
    }

    #[test]
    fn kwallet_is_asked_only_when_the_secret_service_has_nothing_and_its_refusals_count() {
        use chromium::with_kwallet_fallback as fallback;
        let key = || Ok(Some(Zeroizing::new(b"k".to_vec())));
        let none = || Ok(None);
        let absent = || Err(Failure::NoService("kwalletd".into()));
        let locked = || Err(Failure::Locked);
        let unasked = || -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
            panic!("KWallet isn't asked once the Secret Service answered")
        };
        assert!(fallback(key(), unasked).unwrap().is_some());
        assert_eq!(
            fallback(Err(Failure::Locked), unasked),
            Err(Failure::Locked)
        );
        assert!(fallback(none(), key).unwrap().is_some());
        assert_eq!(fallback(none(), none), Ok(None));
        assert_eq!(fallback(none(), absent), Ok(None));
        assert_eq!(fallback(none(), locked), Err(Failure::Locked));
        assert!(fallback(absent(), key).unwrap().is_some());
        assert_eq!(fallback(absent(), locked), Err(Failure::Locked));
        assert!(matches!(
            fallback(absent(), absent),
            Err(Failure::NoService(_))
        ));
    }

    #[test]
    fn a_missing_service_is_an_explicit_error_not_an_empty_store() {
        let failure = connect_failure(oo7::dbus::Error::ZBus(oo7::zbus::Error::Address(
            "no session bus".into(),
        )));
        assert!(matches!(failure, Failure::NoService(_)));
        assert!(matches!(
            connect_failure(oo7::dbus::Error::ZBus(oo7::zbus::Error::InputOutput(
                std::sync::Arc::new(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
            ))),
            Failure::NoService(_)
        ));
        assert!(matches!(
            connect_failure(oo7::dbus::Error::ZBus(oo7::zbus::Error::InputOutput(
                std::sync::Arc::new(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
            ))),
            Failure::Failed(_)
        ));
        assert!(matches!(
            connect_failure(oo7::dbus::Error::Deleted),
            Failure::Failed(_)
        ));
        assert!(failure.message().contains("No Secret Service is running"));
        assert_eq!(failure_of(oo7::dbus::Error::Dismissed), Failure::Locked);
        assert!(chromium::safe_storage("braveBeta").is_some());
        assert_eq!(
            chromium::safe_storage("edgeDev").unwrap().application,
            "microsoft-edge"
        );
        assert_eq!(
            chromium::safe_storage("helium"),
            chromium::safe_storage("chromium")
        );
        assert!(chromium::safe_storage("safari").is_none());
    }
}
