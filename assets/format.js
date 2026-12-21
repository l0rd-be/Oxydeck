// Oxydeck — sizes in the unit of the page, written like the server does.
(() => {
  "use strict";

  const { lang, dataset } = document.documentElement;
  const UNITS = dataset.units.split(" "), BASE = Number(dataset.base);
  const DECIMAL = new Intl.NumberFormat(lang).format(0.5)[1];
  const dec = (v) => (v >= 99.95 ? v.toFixed(0) : v >= 9.995 ? v.toFixed(1) : v.toFixed(2)).replace(".", DECIMAL);

  window.oxydeck = {
    UNITS, BASE, DECIMAL,
    bytes(b) {
      let i = 0;
      while (b >= BASE - 0.5 && i < UNITS.length - 1) { b /= BASE; i++; }
      return i === 0 ? `${Math.round(b)} ${UNITS[0]}` : `${dec(b)} ${UNITS[i]}`;
    },
  };
})();
