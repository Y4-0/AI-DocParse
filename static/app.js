(() => {
  "use strict";

  const SAMPLE_DOCUMENT = {
    document_type: "Tax Invoice",
    document_number: "KT-2026-0142",
    document_date: "2026-12-18",
    seller_name: "Kaveri Tech Instruments Pvt Ltd",
    seller_gstin: "27AABCK4821F1ZS",
    buyer_name: "Deccan Automation Systems LLP",
    buyer_gstin: "29AADCB7383J1Z7",
    place_of_supply: "Karnataka (29)",
    currency: "INR",
    subtotal: 24500.0,
    tax_total: 4410.0,
    grand_total: 28910.0,
    line_items: [
      {
        description: "Industrial Thermal Sensor Module",
        hsn_sac: "9025",
        model: "TS-400",
        make: "Kaveri",
        quantity: 10,
        unit: "pcs",
        unit_price: 1200.0,
        tax_rate: 18,
        line_total: 12000.0,
      },
      {
        description: "DIN-Rail 24V Power Supply",
        hsn_sac: "8504",
        model: "DR-24-5A",
        make: "Kaveri",
        quantity: 5,
        unit: "pcs",
        unit_price: 1800.0,
        tax_rate: 18,
        line_total: 9000.0,
      },
      {
        description: "On-site Calibration & Testing",
        hsn_sac: "9987",
        model: null,
        make: null,
        quantity: 1,
        unit: "lot",
        unit_price: 3500.0,
        tax_rate: 18,
        line_total: 3500.0,
      },
    ],
    notes: "Sample GST invoice. Edit any GSTIN digit or line total to watch Rust verification update live.",
  };

  const state = {
    document: emptyDocument(),
    verification: null,
    currentFile: null,
    hasExtractedCurrentFile: false,
    previewUrl: null,
    health: null,
    verifyTimer: null,
    toastTimer: null,
    elapsedTimer: null,
    activeXhr: null,
    activeRunId: 0,
    verifyRunId: 0,
    isExtracting: false,
    zoom: 1,
  };

  const $ = (id) => document.getElementById(id);
  const el = {
    presetSelect: $("preset-select"),
    providerSelect: $("provider-select"),
    providerHint: $("provider-hint"),
    clearBtn: $("clear-btn"),
    demoBtn: $("demo-btn"),
    aiSampleBtn: $("ai-sample-btn"),
    themeBtn: $("theme-btn"),
    alertBanner: $("alert-banner"),
    alertText: $("alert-text"),
    alertClose: $("alert-close"),
    dropZone: $("drop-zone"),
    fileInput: $("file-input"),
    browseBtn: $("browse-btn"),
    extractBtn: $("extract-btn"),
    stopBtn: $("stop-btn"),
    progressPanel: $("progress-panel"),
    progressStage: $("progress-stage"),
    progressElapsed: $("progress-elapsed"),
    progressFill: $("progress-fill"),
    progressTrack: document.querySelector(".progress-track"),
    progressSteps: document.querySelectorAll(".progress-steps span"),
    zoomBar: $("zoom-bar"),
    zoomOutBtn: $("zoom-out-btn"),
    zoomResetBtn: $("zoom-reset-btn"),
    zoomInBtn: $("zoom-in-btn"),
    previewEmpty: $("preview-empty"),
    pdfPreview: $("pdf-preview"),
    imgPreview: $("img-preview"),
    samplePreview: $("sample-preview"),
    metaSummary: $("meta-summary"),
    loading: $("loading-indicator"),
    badgeOverall: $("badge-overall"),
    badgeSellerGstin: $("badge-seller-gstin"),
    badgeBuyerGstin: $("badge-buyer-gstin"),
    badgeTotals: $("badge-totals"),
    msgSellerGstin: $("msg-seller-gstin"),
    msgBuyerGstin: $("msg-buyer-gstin"),
    msgTotals: $("msg-totals"),
    tabEditor: $("tab-editor"),
    tabJson: $("tab-json"),
    panelEditor: $("panel-editor"),
    panelJson: $("panel-json"),
    jsonOutput: $("json-output"),
    copyJsonBtn: $("copy-json-btn"),
    recalcBtn: $("recalc-btn"),
    lineItemsBody: $("line-items-body"),
    addItemBtn: $("add-item-btn"),
    exportJsonBtn: $("export-json-btn"),
    exportCsvBtn: $("export-csv-btn"),
    toast: $("toast"),
  };

  function emptyDocument() {
    return {
      document_type: null, document_number: null, document_date: null,
      seller_name: null, seller_gstin: null, buyer_name: null, buyer_gstin: null,
      place_of_supply: null, currency: null, subtotal: null, tax_total: null,
      grand_total: null, line_items: [], notes: null,
    };
  }

  function showToast(msg) {
    clearTimeout(state.toastTimer);
    el.toast.textContent = msg;
    el.toast.hidden = false;
    state.toastTimer = setTimeout(() => { el.toast.hidden = true; }, 2200);
  }

  function showError(message) {
    el.alertText.textContent = message;
    el.alertBanner.hidden = false;
  }

  function clearError() {
    el.alertBanner.hidden = true;
    el.alertText.textContent = "";
  }

  function setLoading(isLoading) {
    state.isExtracting = isLoading;
    el.loading.hidden = !isLoading;
    el.stopBtn.hidden = !isLoading;
    el.extractBtn.hidden = isLoading;
    el.extractBtn.disabled = !state.currentFile || isLoading;
    el.extractBtn.textContent = state.hasExtractedCurrentFile ? "Re-extract" : "Extract";
    el.dropZone.setAttribute("aria-busy", String(isLoading));
  }

  function startElapsedTimer() {
    stopElapsedTimer();
    const startedAt = performance.now();
    el.progressElapsed.textContent = "0.0s";
    state.elapsedTimer = setInterval(() => {
      const secs = (performance.now() - startedAt) / 1000;
      el.progressElapsed.textContent = `${secs.toFixed(1)}s`;
    }, 100);
  }

  function stopElapsedTimer() {
    if (state.elapsedTimer) {
      clearInterval(state.elapsedTimer);
      state.elapsedTimer = null;
    }
  }

  function updateProgress(activeStep, stageText, { percent = null, indeterminate = false } = {}) {
    el.progressPanel.hidden = false;
    el.progressStage.textContent = stageText;

    const order = ["prepare", "upload", "extract", "verify"];
    const activeIdx = order.indexOf(activeStep);
    el.progressSteps.forEach((node) => {
      const idx = order.indexOf(node.dataset.step);
      node.classList.toggle("is-done", idx < activeIdx);
      node.classList.toggle("is-active", idx === activeIdx);
    });

    el.progressFill.classList.toggle("is-indeterminate", indeterminate);
    if (indeterminate) {
      el.progressTrack.removeAttribute("aria-valuenow");
    } else if (typeof percent === "number") {
      const clamped = Math.max(0, Math.min(100, Math.round(percent)));
      el.progressFill.style.width = `${clamped}%`;
      el.progressTrack.setAttribute("aria-valuenow", String(clamped));
    }
  }

  function hideProgress() {
    stopElapsedTimer();
    el.progressPanel.hidden = true;
    el.progressFill.classList.remove("is-indeterminate");
    el.progressFill.style.width = "0%";
  }

  function abortActiveExtraction(reasonText) {
    if (!state.activeXhr && !state.isExtracting) return false;
    state.activeRunId += 1;
    if (state.activeXhr) {
      const xhr = state.activeXhr;
      state.activeXhr = null;
      xhr.abort();
    }
    hideProgress();
    setLoading(false);
    if (reasonText) {
      el.metaSummary.textContent = reasonText;
      showToast(reasonText);
    }
    return true;
  }

  function applyTheme(theme) {
    const mode = theme === "light" ? "light" : "dark";
    document.documentElement.dataset.theme = mode;
    el.themeBtn.setAttribute("aria-checked", String(mode === "light"));
    el.themeBtn.title = mode === "dark" ? "Switch to light theme" : "Switch to dark theme";
    try { localStorage.setItem("docparse_theme", mode); } catch {}
  }

  function setZoom(next) {
    state.zoom = Math.max(0.5, Math.min(2.5, Math.round(next * 10) / 10));
    el.imgPreview.style.width = `${Math.round(state.zoom * 100)}%`;
    el.zoomResetBtn.textContent = `${Math.round(state.zoom * 100)}%`;
  }

  function switchTab(mode) {
    const isJson = mode === "json";
    el.tabEditor.classList.toggle("is-active", !isJson);
    el.tabJson.classList.toggle("is-active", isJson);
    el.tabEditor.setAttribute("aria-selected", String(!isJson));
    el.tabJson.setAttribute("aria-selected", String(isJson));
    el.panelEditor.hidden = isJson;
    el.panelJson.hidden = !isJson;
    if (isJson) renderRawJson();
  }

  function renderRawJson() {
    el.jsonOutput.textContent = JSON.stringify(
      { document: state.document, verification: state.verification },
      null,
      2
    );
  }

  function formatBytes(bytes) {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  }

  function formatMoney(v) {
    return typeof v === "number" && Number.isFinite(v)
      ? v.toLocaleString("en-IN", { minimumFractionDigits: 2, maximumFractionDigits: 2 })
      : "";
  }

  function round2(n) { return Math.round(n * 100) / 100; }

  function parseOptStr(v) {
    const t = v.trim();
    return t === "" ? null : t;
  }

  function parseOptNum(v) {
    const t = v.trim();
    if (t === "") return null;
    const n = Number(t);
    return Number.isFinite(n) ? n : null;
  }

  function statusLabel(s) {
    return s === "pass" ? "Pass" : s === "fail" ? "Fail" : s === "warn" ? "Warn" : "Skipped";
  }

  function applyBadge(node, prefix, status, title) {
    const safe = ["pass", "fail", "warn", "skipped"].includes(status) ? status : "skipped";
    node.className = `badge badge-${safe}`;
    node.textContent = `${prefix}: ${statusLabel(safe)}`;
    if (title) node.title = title;
    else node.removeAttribute("title");
  }

  function applyNote(node, status, message) {
    const safe = ["pass", "fail", "warn", "skipped"].includes(status) ? status : "skipped";
    node.className = `check-note is-${safe}`;
    node.textContent = message;
  }

  function updateProviderHint() {
    if (!state.health) return;
    const p = state.health.providers;
    if (el.providerSelect.value === "gemini") {
      el.providerHint.textContent = p.gemini_configured
        ? `Ready · ${p.gemini_model}`
        : "GEMINI_API_KEY not set";
      el.providerHint.className = p.gemini_configured
        ? "provider-hint is-ready"
        : "provider-hint is-warn";
    } else {
      el.providerHint.textContent = `${p.ollama_model} @ ${p.ollama_url}`;
      el.providerHint.className = "provider-hint is-ready";
    }
  }

  async function loadHealth() {
    try {
      const res = await fetch("/api/health");
      if (!res.ok) return;
      state.health = await res.json();
      el.providerSelect.value = state.health.providers.default_provider;
      updateProviderHint();
    } catch {
      el.providerHint.textContent = "Server offline";
      el.providerHint.className = "provider-hint is-offline";
    }
  }

  function clearPreview() {
    if (state.previewUrl) {
      URL.revokeObjectURL(state.previewUrl);
      state.previewUrl = null;
    }
    el.previewEmpty.hidden = true;
    el.pdfPreview.hidden = true;
    el.pdfPreview.removeAttribute("src");
    el.imgPreview.hidden = true;
    el.imgPreview.removeAttribute("src");
    el.zoomBar.hidden = true;
    el.samplePreview.hidden = true;
    el.samplePreview.replaceChildren();
    setZoom(1);
  }

  function showFilePreview(file) {
    clearPreview();
    const url = URL.createObjectURL(file);
    state.previewUrl = url;
    if (file.type === "application/pdf" || file.name.toLowerCase().endsWith(".pdf")) {
      el.pdfPreview.src = url;
      el.pdfPreview.hidden = false;
    } else {
      el.imgPreview.src = url;
      el.imgPreview.hidden = false;
      el.zoomBar.hidden = false;
    }
  }

  function appendText(parent, tag, text, className) {
    const node = document.createElement(tag);
    node.textContent = text;
    if (className) node.className = className;
    parent.appendChild(node);
    return node;
  }

  function showSamplePreview(doc) {
    clearPreview();
    const root = el.samplePreview;

    const head = document.createElement("div");
    head.className = "paper-head";
    const left = document.createElement("div");
    appendText(left, "h2", doc.document_type || "TAX INVOICE");
    appendText(left, "div", doc.seller_name || "");
    const right = document.createElement("div");
    right.style.textAlign = "right";
    appendText(right, "div", `No: ${doc.document_number || ""}`, "mono");
    appendText(right, "div", `Date: ${doc.document_date || ""}`, "mono");
    head.append(left, right);

    const parties = document.createElement("div");
    parties.className = "paper-parties";
    const seller = document.createElement("div");
    appendText(seller, "p", "Seller", "paper-label");
    appendText(seller, "div", doc.seller_name || "");
    appendText(seller, "div", `GSTIN: ${doc.seller_gstin || ""}`, "mono");
    const buyer = document.createElement("div");
    appendText(buyer, "p", "Buyer", "paper-label");
    appendText(buyer, "div", doc.buyer_name || "");
    appendText(buyer, "div", `GSTIN: ${doc.buyer_gstin || ""}`, "mono");
    appendText(buyer, "div", `Place: ${doc.place_of_supply || ""}`);
    parties.append(seller, buyer);

    const table = document.createElement("table");
    table.className = "paper-table";
    const thead = document.createElement("thead");
    const hr = document.createElement("tr");
    ["Item", "HSN", "Qty", "Rate", "Amount"].forEach((l, i) => appendText(hr, "th", l, i >= 2 ? "num" : ""));
    thead.appendChild(hr);
    const tbody = document.createElement("tbody");
    for (const item of doc.line_items) {
      const tr = document.createElement("tr");
      appendText(tr, "td", item.description);
      appendText(tr, "td", item.hsn_sac || "", "mono");
      appendText(tr, "td", `${item.quantity ?? ""} ${item.unit ?? ""}`.trim(), "num");
      appendText(tr, "td", formatMoney(item.unit_price), "num");
      appendText(tr, "td", formatMoney(item.line_total), "num");
      tbody.appendChild(tr);
    }
    table.append(thead, tbody);

    const totals = document.createElement("div");
    totals.className = "paper-totals";
    appendText(totals, "span", "Subtotal");
    appendText(totals, "span", `₹ ${formatMoney(doc.subtotal)}`, "mono");
    appendText(totals, "span", "GST (18%)");
    appendText(totals, "span", `₹ ${formatMoney(doc.tax_total)}`, "mono");
    appendText(totals, "span", "Grand Total", "grand");
    appendText(totals, "span", `₹ ${formatMoney(doc.grand_total)}`, "grand mono");

    root.append(head, parties, table, totals);
    root.hidden = false;
  }

  function renderForm({ skipVerification = false } = {}) {
    document.querySelectorAll("[data-field]").forEach((input) => {
      const val = state.document[input.dataset.field];
      input.value = val === null || val === undefined ? "" : String(val);
    });
    renderLineItems();
    if (!skipVerification) renderVerification();
    if (!el.panelJson.hidden) renderRawJson();
  }

  function renderLineItems() {
    el.lineItemsBody.replaceChildren();
    const cols = [
      { key: "description", type: "text" },
      { key: "hsn_sac", type: "text", cls: "mono" },
      { key: "quantity", type: "number", cls: "num" },
      { key: "unit", type: "text" },
      { key: "unit_price", type: "number", cls: "num" },
      { key: "tax_rate", type: "number", cls: "num" },
      { key: "line_total", type: "number", cls: "num" },
    ];

    state.document.line_items.forEach((item, idx) => {
      const tr = document.createElement("tr");
      cols.forEach(({ key, type, cls }) => {
        const td = document.createElement("td");
        const input = document.createElement("input");
        input.type = type;
        if (type === "number") input.step = "0.01";
        if (cls) input.className = cls;
        const val = item[key];
        input.value = val === null || val === undefined ? "" : String(val);
        input.dataset.itemIndex = String(idx);
        input.dataset.itemKey = key;
        input.dataset.itemType = type;
        td.appendChild(input);
        tr.appendChild(td);
      });

      const checkTd = document.createElement("td");
      checkTd.className = "col-check";
      const badge = document.createElement("span");
      badge.className = "badge badge-skipped";
      badge.dataset.checkIndex = String(idx);
      badge.textContent = "—";
      checkTd.appendChild(badge);
      tr.appendChild(checkTd);

      const delTd = document.createElement("td");
      delTd.className = "col-del";
      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "row-del";
      delBtn.dataset.deleteIndex = String(idx);
      delBtn.title = "Remove line item";
      delBtn.textContent = "×";
      delTd.appendChild(delBtn);
      tr.appendChild(delTd);

      el.lineItemsBody.appendChild(tr);
    });
  }

  function renderVerification() {
    const v = state.verification;
    if (!v) {
      applyBadge(el.badgeOverall, "Overall", "skipped");
      applyBadge(el.badgeSellerGstin, "Seller", "skipped");
      applyBadge(el.badgeBuyerGstin, "Buyer", "skipped");
      applyBadge(el.badgeTotals, "Totals", "skipped");
      applyNote(el.msgSellerGstin, "skipped", "Not checked yet.");
      applyNote(el.msgBuyerGstin, "skipped", "Not checked yet.");
      applyNote(el.msgTotals, "skipped", "Add numeric totals to verify arithmetic.");
      return;
    }

    applyBadge(el.badgeOverall, "Overall", v.overall_status);
    applyBadge(el.badgeSellerGstin, "Seller", v.seller_gstin.status, v.seller_gstin.message);
    applyBadge(el.badgeBuyerGstin, "Buyer", v.buyer_gstin.status, v.buyer_gstin.message);
    applyBadge(el.badgeTotals, "Totals", v.totals.status, v.totals.message);

    applyNote(el.msgSellerGstin, v.seller_gstin.status, v.seller_gstin.message);
    applyNote(el.msgBuyerGstin, v.buyer_gstin.status, v.buyer_gstin.message);
    applyNote(el.msgTotals, v.totals.status, v.totals.message);

    v.line_items.forEach((check) => {
      const badge = el.lineItemsBody.querySelector(`[data-check-index="${check.index}"]`);
      if (!badge) return;
      badge.className = `badge badge-${check.status}`;
      badge.title = check.message;
      badge.textContent =
        check.status === "pass" ? "✓" : check.status === "fail" ? "✗" : check.status === "warn" ? "!" : "—";
    });
    if (!el.panelJson.hidden) renderRawJson();
  }

  function scheduleVerify() {
    clearTimeout(state.verifyTimer);
    state.verifyTimer = setTimeout(runVerify, 180);
  }

  const VERIFY_ERROR_PREFIX = "Verification unavailable:";

  async function runVerify() {
    const verifyId = ++state.verifyRunId;
    try {
      const res = await fetch("/api/verify", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(state.document),
      });
      if (state.verifyRunId !== verifyId) return false;
      if (!res.ok) {
        showError(`${VERIFY_ERROR_PREFIX} server returned HTTP ${res.status}.`);
        return false;
      }
      const report = await res.json();
      if (state.verifyRunId !== verifyId) return false;
      state.verification = report;
      renderVerification();
      if (el.alertText.textContent.startsWith(VERIFY_ERROR_PREFIX)) {
        clearError();
      }
      return true;
    } catch {
      if (state.verifyRunId !== verifyId) return false;
      showError(`${VERIFY_ERROR_PREFIX} could not reach /api/verify. Is the Rust server running?`);
      return false;
    }
  }

  async function recalculateTotals() {
    let subtotal = 0;
    let taxTotal = 0;
    let hasTaxRates = false;

    for (const item of state.document.line_items) {
      if (typeof item.quantity === "number" && typeof item.unit_price === "number") {
        item.line_total = round2(item.quantity * item.unit_price);
      }
      if (typeof item.line_total === "number") {
        subtotal += item.line_total;
        if (typeof item.tax_rate === "number") {
          taxTotal += item.line_total * (item.tax_rate / 100);
          hasTaxRates = true;
        }
      }
    }

    state.document.subtotal = round2(subtotal);
    if (hasTaxRates) {
      state.document.tax_total = round2(taxTotal);
    }
    state.document.grand_total = round2(
      state.document.subtotal + (state.document.tax_total ?? 0)
    );
    renderForm({ skipVerification: true });
    const ok = await runVerify();
    if (ok) showToast("Totals recalculated");
  }

  const MAX_IMAGE_DIM = 2000;

  async function downscaleImageIfNeeded(file) {
    if (file.type === "application/pdf" || file.name.toLowerCase().endsWith(".pdf")) {
      return file;
    }
    if (!file.type.startsWith("image/")) {
      return file;
    }
    let bitmap;
    try {
      bitmap = await createImageBitmap(file);
    } catch {
      return file;
    }
    const maxSide = Math.max(bitmap.width, bitmap.height);
    if (maxSide <= MAX_IMAGE_DIM) {
      bitmap.close();
      return file;
    }
    const scale = MAX_IMAGE_DIM / maxSide;
    const width = Math.max(1, Math.round(bitmap.width * scale));
    const height = Math.max(1, Math.round(bitmap.height * scale));
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      bitmap.close();
      return file;
    }
    ctx.drawImage(bitmap, 0, 0, width, height);
    bitmap.close();

    const outputType = file.type === "image/png" ? "image/png" : "image/jpeg";
    const blob = await new Promise((resolve) =>
      canvas.toBlob(resolve, outputType, 0.88)
    );
    if (!blob || blob.size >= file.size) {
      return file;
    }
    return new File([blob], file.name, { type: outputType });
  }

  function stageFile(file) {
    abortActiveExtraction();
    clearError();
    state.currentFile = file;
    state.hasExtractedCurrentFile = false;
    showFilePreview(file);
    setLoading(false);
    el.metaSummary.textContent = `${file.name} (${formatBytes(file.size)}) · ready — confirm Type & Engine, then click Extract`;
  }

  function uploadWithProgress(url, formData, runId) {
    return new Promise((resolve, reject) => {
      const xhr = new XMLHttpRequest();
      state.activeXhr = xhr;
      xhr.open("POST", url);
      xhr.responseType = "text";

      xhr.upload.onprogress = (event) => {
        if (state.activeRunId !== runId) return;
        if (event.lengthComputable && event.total > 0) {
          const pct = Math.round((event.loaded / event.total) * 100);
          updateProgress("upload", `Uploading (${pct}%)…`, { percent: pct });
          if (pct >= 100) {
            const engine = el.providerSelect.value === "gemini" ? "Gemini" : "Ollama";
            updateProgress("extract", `Extracting with ${engine}…`, { indeterminate: true });
          }
        }
      };

      xhr.upload.onload = () => {
        if (state.activeRunId !== runId) return;
        const engine = el.providerSelect.value === "gemini" ? "Gemini" : "Ollama";
        updateProgress("extract", `Extracting with ${engine}…`, { indeterminate: true });
      };

      xhr.onload = () => {
        if (state.activeXhr === xhr) state.activeXhr = null;
        let data = {};
        try {
          data = JSON.parse(xhr.responseText || "{}");
        } catch {
          data = {};
        }
        resolve({ ok: xhr.status >= 200 && xhr.status < 300, status: xhr.status, data });
      };

      xhr.onerror = () => {
        if (state.activeXhr === xhr) state.activeXhr = null;
        reject(new Error("Could not reach /api/parse. Is the Rust server running?"));
      };

      xhr.onabort = () => {
        if (state.activeXhr === xhr) state.activeXhr = null;
        reject(new DOMException("Extraction cancelled by user.", "AbortError"));
      };

      xhr.send(formData);
    });
  }

  async function extractCurrentFile() {
    const file = state.currentFile;
    if (!file) return;

    abortActiveExtraction();
    clearError();
    const runId = ++state.activeRunId;
    const provider = el.providerSelect.value;
    const preset = el.presetSelect.value;
    const engineLabel = provider === "gemini" ? "Gemini" : "Ollama";

    setLoading(true);
    startElapsedTimer();
    updateProgress("prepare", "Preparing document…", { percent: 15 });
    el.metaSummary.textContent = `${file.name} (${formatBytes(file.size)}) · preparing for ${engineLabel}…`;

    const uploadFile = await downscaleImageIfNeeded(file);
    if (state.activeRunId !== runId) return;

    const sizeNote =
      uploadFile.size < file.size
        ? `${formatBytes(file.size)} → ${formatBytes(uploadFile.size)}`
        : formatBytes(file.size);

    updateProgress("upload", "Uploading (0%)…", { percent: 0 });
    el.metaSummary.textContent = `${file.name} (${sizeNote}) · sending to ${engineLabel}…`;

    const form = new FormData();
    form.append("provider", provider);
    form.append("preset", preset);
    form.append("file", uploadFile);

    try {
      const { ok, status, data } = await uploadWithProgress("/api/parse", form, runId);
      if (state.activeRunId !== runId) return;

      if (!ok) {
        hideProgress();
        showError(data.error || `Request failed with HTTP ${status}.`);
        el.metaSummary.textContent = `${file.name} (${sizeNote}) · failed`;
        return;
      }

      updateProgress("verify", "Applying Rust verification…", { percent: 100 });
      state.document = data.document;
      state.verification = data.verification;
      state.hasExtractedCurrentFile = true;
      renderForm();
      hideProgress();
      el.metaSummary.textContent = `${data.filename} (${sizeNote}) · ${data.provider}/${data.model} · ${data.elapsed_ms} ms`;
      showToast(`Extracted in ${(data.elapsed_ms / 1000).toFixed(1)}s`);
    } catch (err) {
      if (state.activeRunId !== runId || err.name === "AbortError") return;
      hideProgress();
      showError(`Network error calling /api/parse: ${err.message}`);
      el.metaSummary.textContent = `${file.name} · network error`;
    } finally {
      if (state.activeRunId === runId) {
        setLoading(false);
      }
    }
  }

  async function loadDemoData() {
    abortActiveExtraction();
    clearError();
    state.currentFile = null;
    state.hasExtractedCurrentFile = false;
    state.document = structuredClone(SAMPLE_DOCUMENT);
    state.verification = null;
    showSamplePreview(state.document);
    // Paint inputs first without flashing Skipped badges, then update badges once Rust responds.
    renderForm({ skipVerification: true });
    setLoading(false);
    el.metaSummary.textContent = "Demo data (no AI used) · verifying via POST /api/verify…";
    const ok = await runVerify();
    if (ok) {
      el.metaSummary.textContent = "Demo data (no AI used) · live Rust verification active";
    } else {
      renderVerification();
      el.metaSummary.textContent = "Demo data loaded (backend offline — verification unavailable)";
    }
  }

  async function generateSampleInvoicePngFile(doc) {
    const canvas = document.createElement("canvas");
    canvas.width = 1240;
    canvas.height = 1480;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("Canvas 2D context unavailable.");

    ctx.fillStyle = "#ffffff";
    ctx.fillRect(0, 0, canvas.width, canvas.height);

    // Header
    ctx.fillStyle = "#0f172a";
    ctx.font = "bold 46px -apple-system, BlinkMacSystemFont, Helvetica, Arial, sans-serif";
    ctx.fillText("TAX INVOICE", 72, 118);
    ctx.font = "600 26px -apple-system, BlinkMacSystemFont, Helvetica, Arial, sans-serif";
    ctx.fillText(doc.seller_name, 72, 162);

    ctx.textAlign = "right";
    ctx.font = "24px ui-monospace, Menlo, monospace";
    ctx.fillText(`Invoice No: ${doc.document_number}`, 1168, 116);
    ctx.fillText(`Date: ${doc.document_date}`, 1168, 154);
    ctx.fillText(`Currency: ${doc.currency}`, 1168, 192);
    ctx.textAlign = "left";

    ctx.fillStyle = "#0f172a";
    ctx.fillRect(72, 224, 1096, 4);

    // Seller & Buyer
    ctx.fillStyle = "#64748b";
    ctx.font = "bold 18px -apple-system, BlinkMacSystemFont, Helvetica, Arial, sans-serif";
    ctx.fillText("SELLER", 72, 276);
    ctx.fillText("BUYER", 640, 276);

    ctx.fillStyle = "#0f172a";
    ctx.font = "bold 24px -apple-system, BlinkMacSystemFont, Helvetica, Arial, sans-serif";
    ctx.fillText(doc.seller_name, 72, 314);
    ctx.fillText(doc.buyer_name, 640, 314);

    ctx.font = "22px ui-monospace, Menlo, monospace";
    ctx.fillText(`GSTIN: ${doc.seller_gstin}`, 72, 352);
    ctx.fillText(`GSTIN: ${doc.buyer_gstin}`, 640, 352);
    ctx.font = "21px -apple-system, BlinkMacSystemFont, Helvetica, Arial, sans-serif";
    ctx.fillText(`Place of Supply: ${doc.place_of_supply}`, 640, 388);

    // Table header
    const tableY = 468;
    ctx.fillStyle = "#f1f5f9";
    ctx.fillRect(72, tableY, 1096, 54);
    ctx.fillStyle = "#334155";
    ctx.font = "bold 20px -apple-system, BlinkMacSystemFont, Helvetica, Arial, sans-serif";
    ctx.fillText("Description", 92, tableY + 34);
    ctx.fillText("HSN/SAC", 540, tableY + 34);
    ctx.textAlign = "right";
    ctx.fillText("Qty", 720, tableY + 34);
    ctx.fillText("Unit Rate", 875, tableY + 34);
    ctx.fillText("GST %", 990, tableY + 34);
    ctx.fillText("Line Total", 1150, tableY + 34);
    ctx.textAlign = "left";

    // Line items
    let y = tableY + 106;
    for (const item of doc.line_items) {
      ctx.fillStyle = "#0f172a";
      ctx.font = "22px -apple-system, BlinkMacSystemFont, Helvetica, Arial, sans-serif";
      ctx.fillText(item.description, 92, y);
      ctx.font = "20px ui-monospace, Menlo, monospace";
      ctx.fillText(item.hsn_sac || "", 540, y);
      ctx.textAlign = "right";
      ctx.fillText(`${item.quantity} ${item.unit}`, 720, y);
      ctx.fillText(item.unit_price.toFixed(2), 875, y);
      ctx.fillText(`${item.tax_rate}%`, 990, y);
      ctx.fillText(item.line_total.toFixed(2), 1150, y);
      ctx.textAlign = "left";

      ctx.fillStyle = "#cbd5e1";
      ctx.fillRect(72, y + 28, 1096, 1.5);
      y += 78;
    }

    // Totals block
    const totalsY = y + 48;
    const drawTotalRow = (label, value, rowY, bold = false) => {
      ctx.fillStyle = bold ? "#0f172a" : "#334155";
      ctx.font = `${bold ? "bold " : ""}25px -apple-system, BlinkMacSystemFont, Helvetica, Arial, sans-serif`;
      ctx.textAlign = "left";
      ctx.fillText(label, 760, rowY);
      ctx.font = `${bold ? "bold " : ""}25px ui-monospace, Menlo, monospace`;
      ctx.textAlign = "right";
      ctx.fillText(`INR ${value.toFixed(2)}`, 1150, rowY);
      ctx.textAlign = "left";
    };

    drawTotalRow("Subtotal", doc.subtotal, totalsY);
    drawTotalRow("Tax Total (GST 18%)", doc.tax_total, totalsY + 48);
    ctx.fillStyle = "#0f172a";
    ctx.fillRect(760, totalsY + 66, 390, 3);
    drawTotalRow("Grand Total", doc.grand_total, totalsY + 110, true);

    // Footer note
    ctx.fillStyle = "#64748b";
    ctx.font = "19px -apple-system, BlinkMacSystemFont, Helvetica, Arial, sans-serif";
    ctx.fillText("Generated real PNG sample for end-to-end AI extraction testing.", 72, 1380);

    const blob = await new Promise((resolve) => canvas.toBlob(resolve, "image/png"));
    if (!blob) throw new Error("Failed generating sample invoice PNG.");
    return new File([blob], "sample-gst-invoice.png", { type: "image/png" });
  }

  async function runRealAiSample() {
    clearError();
    try {
      const sampleFile = await generateSampleInvoicePngFile(SAMPLE_DOCUMENT);
      stageFile(sampleFile);
      el.presetSelect.value = "gst_invoice";
      await extractCurrentFile();
    } catch (err) {
      showError(`Could not generate sample PNG: ${err.message}`);
    }
  }

  function downloadFile(filename, content, mimeType) {
    const blob = new Blob([content], { type: mimeType });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
  }

  function csvCell(v) {
    const s = v === null || v === undefined ? "" : String(v);
    return /[",\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
  }

  function exportBaseName() {
    const raw = state.document.document_number || "parsed-document";
    return raw.toLowerCase().replace(/[^a-z0-9-_]+/g, "-").replace(/^-|-$/g, "") || "parsed-document";
  }

  function exportJson() {
    downloadFile(
      `${exportBaseName()}.json`,
      JSON.stringify({ document: state.document, verification: state.verification }, null, 2),
      "application/json;charset=utf-8"
    );
    showToast("Exported JSON");
  }

  function exportCsv() {
    const d = state.document;
    const headers = [
      "document_type", "document_number", "document_date", "seller_name", "seller_gstin",
      "buyer_name", "buyer_gstin", "place_of_supply", "currency", "description", "hsn_sac",
      "quantity", "unit", "unit_price", "tax_rate", "line_total", "subtotal", "tax_total", "grand_total",
    ];
    const items = d.line_items.length > 0 ? d.line_items : [{}];
    const rows = items.map((i) =>
      [
        d.document_type, d.document_number, d.document_date, d.seller_name, d.seller_gstin,
        d.buyer_name, d.buyer_gstin, d.place_of_supply, d.currency, i.description, i.hsn_sac,
        i.quantity, i.unit, i.unit_price, i.tax_rate, i.line_total, d.subtotal, d.tax_total, d.grand_total,
      ].map(csvCell).join(",")
    );
    downloadFile(`${exportBaseName()}.csv`, [headers.join(","), ...rows].join("\r\n"), "text/csv;charset=utf-8");
    showToast("Exported CSV");
  }

  function clearAll() {
    abortActiveExtraction();
    state.verifyRunId += 1;
    clearTimeout(state.verifyTimer);
    state.verifyTimer = null;
    clearError();
    state.currentFile = null;
    state.hasExtractedCurrentFile = false;
    el.fileInput.value = "";
    clearPreview();
    el.previewEmpty.hidden = false;
    hideProgress();
    setLoading(false);
    state.document = emptyDocument();
    state.verification = null;
    renderForm();
    el.metaSummary.textContent = "Ready";
    showToast("Cleared file and editor data");
  }

  // Event wiring
  try { applyTheme(localStorage.getItem("docparse_theme") || "dark"); } catch { applyTheme("dark"); }
  el.themeBtn.addEventListener("click", () =>
    applyTheme(document.documentElement.dataset.theme === "dark" ? "light" : "dark")
  );
  el.providerSelect.addEventListener("change", updateProviderHint);
  el.clearBtn.addEventListener("click", clearAll);
  el.demoBtn.addEventListener("click", loadDemoData);
  el.aiSampleBtn.addEventListener("click", runRealAiSample);
  el.alertClose.addEventListener("click", clearError);
  el.tabEditor.addEventListener("click", () => switchTab("editor"));
  el.tabJson.addEventListener("click", () => switchTab("json"));
  el.recalcBtn.addEventListener("click", recalculateTotals);
  el.exportJsonBtn.addEventListener("click", exportJson);
  el.exportCsvBtn.addEventListener("click", exportCsv);
  el.zoomOutBtn.addEventListener("click", () => setZoom(state.zoom - 0.2));
  el.zoomResetBtn.addEventListener("click", () => setZoom(1));
  el.zoomInBtn.addEventListener("click", () => setZoom(state.zoom + 0.2));

  el.copyJsonBtn.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(el.jsonOutput.textContent || "");
      showToast("Copied JSON to clipboard");
    } catch {
      showError("Clipboard access is unavailable in this browser.");
    }
  });

  el.browseBtn.addEventListener("click", (e) => { e.stopPropagation(); el.fileInput.click(); });
  el.extractBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    extractCurrentFile();
  });
  el.stopBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    abortActiveExtraction("Extraction stopped");
  });
  el.dropZone.addEventListener("click", () => el.fileInput.click());
  el.dropZone.addEventListener("keydown", (e) => {
    if (e.key === "Enter" || e.key === " ") { e.preventDefault(); el.fileInput.click(); }
  });
  el.fileInput.addEventListener("change", () => {
    const file = el.fileInput.files?.[0];
    if (file) stageFile(file);
    el.fileInput.value = "";
  });

  ["dragenter", "dragover"].forEach((evt) =>
    el.dropZone.addEventListener(evt, (e) => { e.preventDefault(); el.dropZone.classList.add("drag-over"); })
  );
  ["dragleave", "drop"].forEach((evt) =>
    el.dropZone.addEventListener(evt, (e) => { e.preventDefault(); el.dropZone.classList.remove("drag-over"); })
  );
  el.dropZone.addEventListener("drop", (e) => {
    const file = e.dataTransfer?.files?.[0];
    if (file) stageFile(file);
  });

  document.querySelectorAll("[data-field]").forEach((input) => {
    input.addEventListener("input", () => {
      state.document[input.dataset.field] =
        input.dataset.type === "number" ? parseOptNum(input.value) : parseOptStr(input.value);
      scheduleVerify();
    });
  });

  el.lineItemsBody.addEventListener("input", (e) => {
    const target = e.target;
    if (!(target instanceof HTMLInputElement)) return;
    const idx = Number(target.dataset.itemIndex);
    const key = target.dataset.itemKey;
    if (!Number.isInteger(idx) || !state.document.line_items[idx]) return;
    state.document.line_items[idx][key] =
      key === "description"
        ? target.value
        : target.dataset.itemType === "number"
          ? parseOptNum(target.value)
          : parseOptStr(target.value);
    scheduleVerify();
  });

  el.lineItemsBody.addEventListener("click", (e) => {
    const target = e.target;
    if (!(target instanceof HTMLElement) || target.dataset.deleteIndex === undefined) return;
    state.document.line_items.splice(Number(target.dataset.deleteIndex), 1);
    renderLineItems();
    renderVerification();
    scheduleVerify();
  });

  el.addItemBtn.addEventListener("click", () => {
    state.document.line_items.push({
      description: "", hsn_sac: null, model: null, make: null,
      quantity: 1, unit: "pcs", unit_price: 0, tax_rate: 18, line_total: 0,
    });
    renderLineItems();
    renderVerification();
    scheduleVerify();
  });

  loadHealth();
})();
