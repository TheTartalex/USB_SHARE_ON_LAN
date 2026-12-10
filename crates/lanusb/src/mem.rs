//! Memoria: restituire al sistema quella liberata.
//!
//! L'allocatore di glibc (Linux) tiene per sé la memoria liberata dopo un
//! picco (trasferimenti, anteprime, scansioni) e il processo resta «grosso»
//! anche a riposo. Qui si limita il numero di zone dell'allocatore e, ogni
//! mezzo minuto, si rende al sistema ciò che è libero. Altrove non serve.

/// Da chiamare una volta nei processi che restano accesi (server, GUI).
pub fn start_trimmer() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            // SAFETY: mallopt e malloc_trim sono sicure da chiamare in
            // qualsiasi momento; cambiano solo le scelte dell'allocatore.
            unsafe {
                libc::mallopt(libc::M_ARENA_MAX, 4);
            }
            let _ = std::thread::Builder::new().name("lanusb-mem".into()).stack_size(64 * 1024).spawn(|| loop {
                std::thread::sleep(std::time::Duration::from_secs(30));
                trim();
            });
        });
    }
}

/// Rende subito al sistema la memoria libera (dopo un lavoro grande).
pub fn trim() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: vedi sopra.
    unsafe {
        libc::malloc_trim(0);
    }
}
