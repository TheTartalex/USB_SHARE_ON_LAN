//! Server MCP (Model Context Protocol) su stdio: un assistente come Claude
//! Desktop può vedere i dispositivi LanUSB, collegarli e scollegarli.
//!
//! Configurazione dell'assistente: comando `lanusb` con argomento `mcp`.
//! Gli strumenti passano dall'API locale dell'agente ([`crate::automation`]),
//! quindi i dispositivi collegati restano collegati anche dopo la chiusura
//! dell'assistente, come quelli presi dalla finestra.

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const PROTOCOL: &str = "2025-06-18";

/// Strumenti offerti.
pub fn tools() -> Value {
    let server = json!({ "type": "string", "description": "Server LanUSB (nome, indirizzo o identificativo); vuoto = quello abituale" });
    let device = json!({ "type": "string", "description": "Dispositivo: nome, parte del nome o chiave" });
    json!([
        { "name": "status", "description": "Stato di LanUSB su questo PC: dispositivi collegati, preferiti, streaming in corso.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "list_devices", "description": "Dispositivi USB offerti da un server LanUSB, con chi li sta usando.", "inputSchema": { "type": "object", "properties": { "server": server } } },
        { "name": "connect", "description": "Collega un dispositivo del server a questo PC in USB fisico (resta collegato finché non lo si scollega o passa a un altro PC).", "inputSchema": { "type": "object", "properties": { "device": device, "server": server }, "required": ["device"] } },
        { "name": "disconnect", "description": "Scollega un dispositivo collegato da qui, oppure tutti (all=true, come «Scollega tutto»).", "inputSchema": { "type": "object", "properties": { "device": device, "server": server, "all": { "type": "boolean" } } } },
        { "name": "set_favorite", "description": "Aggiunge o toglie un preferito (collegato a ogni accesso; con stream_only solo durante lo streaming di giochi).", "inputSchema": { "type": "object", "properties": { "device": device, "on": { "type": "boolean" }, "stream_only": { "type": "boolean" }, "server": server }, "required": ["device", "on"] } },
        { "name": "stream", "description": "Segnala l'inizio (active=true) o la fine di una sessione di streaming di giochi: i preferiti «solo durante lo streaming» si collegano o si rilasciano.", "inputSchema": { "type": "object", "properties": { "active": { "type": "boolean" }, "provider": { "type": "string" }, "minutes": { "type": "integer", "minimum": 1 } }, "required": ["active"] } },
        { "name": "printer_status", "description": "Stato di una stampante condivisa (AutoShare): pronta o ferma, materiali (inchiostro, toner, nastro, carta) e avvisi come carta finita o sportello aperto.", "inputSchema": { "type": "object", "properties": { "device": device, "server": server }, "required": ["device"] } },
        { "name": "camera", "description": "Fotocamera condivisa (AutoShare, serve gphoto2 sul server): action=list elenca modello e foto sulla scheda; action=shoot scatta e salva la foto in Immagini/LanUSB su questo PC; action=new scarica in Immagini/LanUSB le foto della scheda che lì mancano ancora; action=settings legge le impostazioni di scatto (ISO, tempo, diaframma...) e con changes le cambia, usando solo i valori che la fotocamera offre.", "inputSchema": { "type": "object", "properties": { "device": device, "server": server, "action": { "type": "string", "enum": ["list", "shoot", "new", "settings"] }, "changes": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Per action=settings: nome → valore, es. {\"iso\": \"400\"}" } }, "required": ["device"] } }
    ])
}

/// Esegue uno strumento chiamando l'API locale.
async fn call_tool(name: &str, args: &Value) -> anyhow::Result<Value> {
    use crate::automation::call;
    use reqwest::Method;
    let server = args.get("server").and_then(Value::as_str).filter(|s| !s.is_empty());
    match name {
        "status" => call(Method::GET, "/api/v1/status", None).await,
        "list_devices" => {
            let q = server.map(|s| format!("?server={}", urlencode(s))).unwrap_or_default();
            call(Method::GET, &format!("/api/v1/devices{q}"), None).await
        }
        "connect" => call(Method::POST, "/api/v1/connect", Some(json!({ "device": args.get("device"), "server": server }))).await,
        "disconnect" => call(Method::POST, "/api/v1/disconnect", Some(json!({ "device": args.get("device"), "server": server, "all": args.get("all").and_then(Value::as_bool).unwrap_or(false) }))).await,
        "set_favorite" => call(Method::POST, "/api/v1/favorites", Some(json!({ "device": args.get("device"), "on": args.get("on").and_then(Value::as_bool).unwrap_or(true), "stream_only": args.get("stream_only").and_then(Value::as_bool).unwrap_or(false), "server": server }))).await,
        "stream" => call(Method::POST, "/api/v1/stream", Some(json!({ "active": args.get("active").and_then(Value::as_bool).unwrap_or(false), "provider": args.get("provider").and_then(Value::as_str).unwrap_or(""), "minutes": args.get("minutes") }))).await,
        "printer_status" => {
            let device = args.get("device").and_then(Value::as_str).unwrap_or("");
            let q = server.map(|s| format!("&server={}", urlencode(s))).unwrap_or_default();
            call(Method::GET, &format!("/api/v1/printer?device={}{q}", urlencode(device)), None).await
        }
        "camera" => call(Method::POST, "/api/v1/camera", Some(json!({ "device": args.get("device"), "server": server, "action": args.get("action").and_then(Value::as_str).unwrap_or("list"), "changes": args.get("changes").filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({})) }))).await,
        other => anyhow::bail!("strumento sconosciuto: {other}"),
    }
}

fn urlencode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Risposta a un messaggio JSON-RPC (`None` per le notifiche).
pub async fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let result = match method {
        "initialize" => {
            let version = msg.pointer("/params/protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "lanusb", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Dispositivi USB condivisi in rete con LanUSB: prima list_devices, poi connect/disconnect. I nomi dei dispositivi possono essere parziali."
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let name = msg.pointer("/params/name").and_then(Value::as_str).unwrap_or("");
            let args = msg.pointer("/params/arguments").cloned().unwrap_or(json!({}));
            match call_tool(name, &args).await {
                Ok(v) => json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }], "structuredContent": v, "isError": false }),
                Err(e) => json!({ "content": [{ "type": "text", "text": format!("{e:#}") }], "isError": true }),
            }
        }
        _ => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("metodo sconosciuto: {method}") } })),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// `lanusb mcp`: un messaggio JSON per riga su stdin, risposte su stdout.
pub async fn run() -> anyhow::Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&msg).await,
            Err(e) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } })),
        };
        if let Some(r) = reply {
            out.write_all(serde_json::to_string(&r)?.as_bytes()).await?;
            out.write_all(b"\n").await?;
            out.flush().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn protocol_basics() {
        let init = handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } })).await.unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "lanusb");
        assert!(handle(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await.is_none());
        let list = handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).await.unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["status", "list_devices", "connect", "disconnect", "set_favorite", "stream", "printer_status", "camera"]);
        let bad = handle(&json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" })).await.unwrap();
        assert_eq!(bad["error"]["code"], -32601);
        assert_eq!(urlencode("Lab PC 1"), "Lab%20PC%201");
    }
}
