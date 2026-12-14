(() => {
  const language = document.documentElement.lang === 'en' ? 'en' : 'fr';
  const current = new URL(location.href);
  let saved;
  try { saved = localStorage.getItem('aede-language'); } catch {}
  // The directory URL can negotiate the language. The explicit French
  // index.html must also work when the browser cannot store a preference.
  if (language === 'fr' && current.pathname.endsWith('/') &&
      (saved === 'en' || (!saved && !navigator.language.toLowerCase().startsWith('fr')))) {
    location.replace(new URL('en/' + current.search + current.hash, current).href);
  }
  document.addEventListener('click', event => {
    const link = event.target.closest('[data-lang]');
    if (!link) return;
    try { localStorage.setItem('aede-language', link.dataset.lang); } catch {}
    // Both homepages are built from the same template and share their IDs.
    link.hash = location.hash;
  });
})();
