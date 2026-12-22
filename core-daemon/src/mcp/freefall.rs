//! Optional desktop agent. The protocol is stock Freefall MCP; the user retains
//! both the Vetro per-call confirmation and Freefall's own mode/OS consent.
use super::*;
pub const ID: &str = "freefall";
const ARCHIVE:&str="https://github.com/walidboulanouar/freefall/archive/refs/tags/v0.3.0.zip#sha256=cbaaaf3d2ada068208d4b755dd32f37ceb5e2d5b933006f7350be62885d0e27e";
pub fn preset() -> McpPreset {
    McpPreset {
        id: "preset-freefall".into(),name:"Freefall".into(),
        description: "Управление ПК · Freefall 0.3.0. Первый запуск загрузит зависимости. Режим Drive требует отдельного согласия в Freefall.".into(),
        transport:"stdio".into(),command:"uvx".into(),
        args:vec!["--from".into(),ARCHIVE.into(),"freefall".into(),"mcp".into()],
        lazy_runtime:"uvx".into(),
    }
}

pub fn seed(conn: &Connection) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS builtin_integrations(id TEXT PRIMARY KEY);")?;
    if tx.execute(
        "INSERT OR IGNORE INTO builtin_integrations VALUES(?1)",
        [ID],
    )? == 1
    {
        let p = preset();
        tx.execute("INSERT OR IGNORE INTO mcp_servers(id,name,description,transport,command,args_json,enabled,require_confirm_dangerous,created_at_ms)
              SELECT ?1,?2,?3,?4,?5,?6,1,1,0 WHERE NOT EXISTS (SELECT 1 FROM mcp_servers WHERE lower(name)='freefall')",
            rusqlite::params![ID,p.name,p.description,p.transport,p.command,serde_json::to_string(&p.args)?])?;
    }
    tx.commit()?;
    Ok(())
}

pub async fn launcher(http: &Client, tools: &Path) -> Result<PathBuf> {
    use crate::backends::install;
    let (name, size, digest) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => (
            "uv-x86_64-pc-windows-msvc.zip",
            15809813,
            "4599e5fcab7f4eb1c1524c2ead0a95f825971b5d32015cdc22477193b4b7e27f",
        ),
        ("windows", "aarch64") => (
            "uv-aarch64-pc-windows-msvc.zip",
            16033577,
            "8499027486706f43a068b484e8ff22cc2eafe84d9207da46de848832544ff404",
        ),
        ("linux", "x86_64") => (
            "uv-x86_64-unknown-linux-gnu.tar.gz",
            17300110,
            "5ef099434875a9c9178db4c6d058b829f9b0619aaf9258ee38dec848acc216b9",
        ),
        ("linux", "aarch64") => (
            "uv-aarch64-unknown-linux-gnu.tar.gz",
            16372297,
            "8c02faed8eca1fba99194a9ee56c4795ff78d894bb28559cc2898257d7a88fef",
        ),
        ("macos", "x86_64") => (
            "uv-x86_64-apple-darwin.tar.gz",
            17705571,
            "07fdb9ee2c47f75a690aa112499a47795d16f4d4c6003e1fb039d129a7f75f45",
        ),
        ("macos", "aarch64") => (
            "uv-aarch64-apple-darwin.tar.gz",
            14761448,
            "9f29a3f22aff771cb5695eb5e3f77e359177e6d09ea0278b0aa3928ec6b63fb1",
        ),
        _ => bail!("Установите uvx для этой платформы"),
    };
    let root = tools.join("freefall-uv-0.14.0");
    let relative = if cfg!(windows) {
        PathBuf::from("uvx.exe")
    } else {
        PathBuf::from(name.trim_end_matches(".tar.gz")).join("uvx")
    };
    let target = root.join(&relative);
    if target.is_file() {
        return Ok(target);
    }
    tokio::fs::create_dir_all(tools).await?;
    let dir = tempfile::tempdir_in(tools)?;
    let archive = dir.path().join(name);
    let unpacked = dir.path().join("unpacked");
    tokio::fs::create_dir(&unpacked).await?;
    let response = http
        .get(format!(
            "https://github.com/astral-sh/uv/releases/download/0.14.0/{name}"
        ))
        .timeout(Duration::from_secs(180))
        .send()
        .await?
        .error_for_status()?;
    install::save(response, &archive, Some(digest), size, |_| {}).await?;
    install::unpack(&archive, &unpacked).await?;
    ensure!(
        unpacked.join(relative).is_file(),
        "В архиве отсутствует uvx"
    );
    if let Err(e) = tokio::fs::rename(unpacked, &root).await {
        if !target.is_file() {
            return Err(e.into());
        }
    }
    Ok(target)
}

#[test]
fn desktop_default_can_be_disabled_or_removed() -> Result<()> {
    let conn = Connection::open_in_memory()?;
    init_mcp_schema(&conn)?;
    seed(&conn)?;
    let mut freefall = get_server(&conn, ID)?.unwrap();
    assert!(freefall.enabled && freefall.require_confirm_dangerous);
    assert!(sensitive_tool("freefall_observe") && sensitive_tool("freefall_act"));
    freefall.enabled = false;
    upsert_server(&conn, &freefall)?;
    seed(&conn)?;
    assert!(!get_server(&conn, ID)?.unwrap().enabled);
    conn.execute("DELETE FROM mcp_servers", [])?;
    seed(&conn)?;
    assert!(list_servers(&conn)?.is_empty());
    Ok(())
}
