// Collegamenti diretti ai file dell'ultima versione. Senza risposta da
// GitHub restano quelli alla pagina della release, che funzionano sempre.
fetch('https://api.github.com/repos/TheTartalex/USB_SHARE_ON_LAN/releases/latest')
  .then((r) => (r.ok ? r.json() : Promise.reject(r.status)))
  .then((rel) => {
    for (const a of document.querySelectorAll('a[data-file]')) {
      const f = rel.assets.find((x) => x.name.endsWith(a.dataset.file) && !x.name.includes('offline'));
      if (f && f.browser_download_url.startsWith('https://github.com/')) a.href = f.browser_download_url;
    }
    const v = document.querySelector('.ver');
    v.textContent = v.dataset.text.replace('%', rel.tag_name.replace(/^v/, ''));
  })
  .catch(() => {});

const b = document.querySelector('.cmd button');
b.addEventListener('click', async () => {
  const code = document.querySelector('.cmd code');
  try {
    await navigator.clipboard.writeText(code.textContent);
    b.textContent = b.dataset.done;
    setTimeout(() => { b.textContent = b.dataset.copy; }, 2000);
  } catch (_) {
    getSelection().selectAllChildren(code);
  }
});
