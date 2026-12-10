// @ts-check

import { ICONS, el, icon } from "../atoms/dom.js";

/**
 * Format a Unix epoch (seconds) into a short French relative or date string.
 * @param {number} epochSec
 * @returns {string}
 */
export function formatRelativeFrench(epochSec) {
  if (!epochSec) return "Jamais";
  const nowSec = Math.floor(Date.now() / 1000);
  const diff = Math.max(0, nowSec - epochSec);
  if (diff < 60) return "À l'instant";
  if (diff < 3600) {
    const mins = Math.floor(diff / 60);
    return `Il y a ${mins} min`;
  }
  if (diff < 86400) {
    const hrs = Math.floor(diff / 3600);
    return `Il y a ${hrs} h`;
  }
  const d = new Date(epochSec * 1000);
  return d.toLocaleString("fr-FR", {
    day: "2-digit",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/**
 * Return the icon path & CSS tone for a given alert severity.
 * @param {"critical"|"warning"|"notice"} severity
 */
function severityVisual(severity) {
  if (severity === "critical") {
    return {
      ic: ICONS.alertCircle,
      tone: "is-critical",
      label: "Alerte critique : mot de passe compromis ou très faible",
    };
  }
  if (severity === "warning") {
    return {
      ic: ICONS.alertCircle,
      tone: "is-warning",
      label: "Attention : mot de passe faible, réutilisé ou HTTP non chiffré",
    };
  }
  return {
    ic: ICONS.alertTriangle,
    tone: "is-notice",
    label: "Double authentification (2FA) disponible sur ce site",
  };
}

/**
 * Small crisp severity badge placed on affected rows in the item list.
 * @param {"critical"|"warning"|"notice"|undefined|null} severity
 * @returns {HTMLElement | null}
 */
export function makeItemSeverityBadge(severity) {
  if (!severity) return null;
  const vis = severityVisual(severity);
  const badge = el("span", "", `watchtower-row-badge ${vis.tone}`);
  badge.title = vis.label;
  badge.setAttribute("aria-label", vis.label);
  badge.append(icon(vis.ic, 14));
  return badge;
}

/**
 * Compact 1-line macOS reminder banner shown at the top of an item detail view.
 * @param {{
 *   item: any,
 *   alerts: any[],
 *   onOpenUrl: (url: string) => void,
 *   onEditItem: () => void,
 *   onDismiss: (alertKey: string) => Promise<void>,
 *   onOpenDrawer: () => void,
 * }} opts
 * @returns {HTMLElement | null}
 */
export function buildItemSecurityBanner({
  item,
  alerts,
  onOpenUrl,
  onEditItem,
  onDismiss,
  onOpenDrawer,
}) {
  if (!alerts.length) return null;
  const top = alerts[0];
  const vis = severityVisual(top.severity);
  const banner = el("div", "", `watchtower-item-banner ${vis.tone}`);

  const left = el("div", "", "watchtower-item-banner-left");
  const icWrap = el("span", "", "watchtower-item-banner-icon");
  icWrap.append(icon(vis.ic, 15));
  const textCol = el("div", "", "watchtower-item-banner-text");

  let heading = "Rappel de sécurité";
  if (top.kind === "breached_password") heading = "Mot de passe compromis";
  else if (top.kind === "weak_password") heading = "Mot de passe faible";
  else if (top.kind === "reused_password") heading = "Mot de passe réutilisé";
  else if (top.kind === "insecure_http") heading = "Lien HTTP non chiffré";
  else if (top.kind === "two_fa_available") heading = "Double authentification (2FA) disponible";

  const headRow = el("div", "", "watchtower-item-banner-head");
  headRow.append(el("strong", heading));
  if (alerts.length > 1) {
    const moreBtn = el("button", `+${alerts.length - 1} autre${alerts.length > 2 ? "s" : ""}`, "watchtower-more-pill");
    moreBtn.type = "button";
    moreBtn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      onOpenDrawer();
    });
    headRow.append(moreBtn);
  }
  textCol.append(headRow, el("p", top.detail || ""));
  left.append(icWrap, textCol);

  const actions = el("div", "", "watchtower-item-banner-actions");
  if (top.kind === "two_fa_available") {
    if (top.action_url) {
      const setupBtn = el("button", "", "btn btn-secondary btn-sm");
      setupBtn.type = "button";
      setupBtn.append(document.createTextNode("Activer la 2FA "), icon(ICONS.externalLink, 12));
      setupBtn.addEventListener("click", () => onOpenUrl(top.action_url));
      actions.append(setupBtn);
    } else if (!item.readonly && !item.autofill_only) {
      const addTotpBtn = el("button", "Ajouter 2FA", "btn btn-secondary btn-sm");
      addTotpBtn.type = "button";
      addTotpBtn.addEventListener("click", onEditItem);
      actions.append(addTotpBtn);
    }
  } else if (!item.readonly && !item.autofill_only) {
    const editBtn = el("button", "Modifier", "btn btn-secondary btn-sm");
    editBtn.type = "button";
    editBtn.addEventListener("click", onEditItem);
    actions.append(editBtn);
  }

  const ignoreBtn = el("button", "Ignorer", "btn btn-ghost btn-sm");
  ignoreBtn.type = "button";
  ignoreBtn.title = "Ne plus afficher ce rappel pour cet élément";
  ignoreBtn.addEventListener("click", async () => {
    ignoreBtn.disabled = true;
    await onDismiss(top.key);
  });
  actions.append(ignoreBtn);

  banner.append(left, actions);
  return banner;
}

/**
 * Map activity event kind to a clean icon and tone.
 * @param {string} kind
 */
function activityVisual(kind) {
  switch (kind) {
    case "unlock":
      return { ic: ICONS.lock, tone: "tone-green" };
    case "unlock_failed":
      return { ic: ICONS.alertCircle, tone: "tone-red" };
    case "totp_enabled":
      return { ic: ICONS.shield, tone: "tone-green" };
    case "totp_disabled":
      return { ic: ICONS.alertTriangle, tone: "tone-amber" };
    case "master_password_changed":
      return { ic: ICONS.key, tone: "tone-blue" };
    case "recovery_code_created":
    case "recovery_code_revoked":
      return { ic: ICONS.shield, tone: "tone-indigo" };
    case "export":
      return { ic: ICONS.importIcon, tone: "tone-amber" };
    case "breach_check":
      return { ic: ICONS.privacy, tone: "tone-blue" };
    case "tfa_refresh":
      return { ic: ICONS.globe, tone: "tone-blue" };
    default:
      return { ic: ICONS.clock, tone: "tone-slate" };
  }
}

/**
 * Render the notification bell popover/drawer (Alerts + Encrypted Activity Log).
 * @param {{
 *   auditPayload: any,
 *   tab: "alerts" | "journal",
 *   filter: "all" | "breached" | "two_fa" | "passwords" | "account",
 *   hibpBusy: boolean,
 *   activityEvents: any[],
 *   activityLoading: boolean,
 *   showAccountBadges: boolean,
 *   onTabChange: (tab: "alerts" | "journal") => void,
 *   onFilterChange: (filter: "all" | "breached" | "two_fa" | "passwords" | "account") => void,
 *   onRunHibp: () => Promise<void>,
 *   onOpenAlert: (alert: any) => void,
 *   onOpenExternal: (url: string) => void,
 *   onDismissAlert: (alertKey: string) => Promise<void>,
 *   onRestoreAll: () => Promise<void>,
 *   onClearActivity: () => Promise<void>,
 *   onClose: () => void,
 * }} opts
 * @returns {HTMLElement}
 */
export function buildWatchtowerDrawer(opts) {
  const report = opts.auditPayload?.report || {
    score: 100,
    total_logins: 0,
    alerts: [],
    dismissed_count: 0,
    counts: { total: 0, critical: 0, warning: 0, notice: 0, breached: 0, weak: 0, reused: 0, two_fa_available: 0, insecure_http: 0, account: 0 },
  };
  const counts = report.counts || {};
  const totalAlerts = Number(counts.total || report.alerts?.length || 0);
  const score = Number(report.score ?? 100);
  const scoreTone = score >= 80 ? "is-good" : score >= 55 ? "is-warn" : "is-bad";

  const panel = el("section", "", "watchtower-drawer");
  panel.setAttribute("role", "dialog");
  panel.setAttribute("aria-label", "Centre de sécurité et journal local");
  panel.addEventListener("click", (ev) => ev.stopPropagation());

  /* Header */
  const head = el("div", "", "watchtower-drawer-head");
  const headLeft = el("div", "", "watchtower-drawer-title");
  headLeft.append(
    el("h3", "Centre de sécurité"),
    el("span", `${score}/100`, `watchtower-score-pill ${scoreTone}`),
  );
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 15));
  closeBtn.addEventListener("click", opts.onClose);
  head.append(headLeft, closeBtn);

  /* Segmented tabs: Alertes | Journal */
  const tabs = el("div", "", "watchtower-tabs");
  const alertsTab = el(
    "button",
    totalAlerts > 0 ? `Alertes (${totalAlerts})` : "Alertes",
    `watchtower-tab${opts.tab === "alerts" ? " is-active" : ""}`,
  );
  alertsTab.type = "button";
  alertsTab.addEventListener("click", () => opts.onTabChange("alerts"));

  const journalTab = el(
    "button",
    "Journal",
    `watchtower-tab${opts.tab === "journal" ? " is-active" : ""}`,
  );
  journalTab.type = "button";
  journalTab.addEventListener("click", () => opts.onTabChange("journal"));
  tabs.append(alertsTab, journalTab);

  const body = el("div", "", "watchtower-drawer-body");

  if (opts.tab === "alerts") {
    /* Opt-in HIBP check strip */
    const hibpBar = el("div", "", "watchtower-hibp-bar");
    const hibpInfo = el("div", "", "watchtower-hibp-info");
    const lastEpoch = Number(opts.auditPayload?.hibp_last_checked_epoch || 0);
    hibpInfo.append(
      el("strong", "Fuites de mots de passe (anonyme)"),
      el(
        "span",
        lastEpoch
          ? `Dernière vérification : ${formatRelativeFrench(lastEpoch)} · 5 caractères SHA-1`
          : "Optionnel : seuls 5 caractères d'empreinte sont envoyés à Have I Been Pwned.",
      ),
    );
    const hibpBtn = el(
      "button",
      opts.hibpBusy ? "Vérification…" : "Vérifier",
      "btn btn-secondary btn-sm",
    );
    hibpBtn.type = "button";
    hibpBtn.disabled = opts.hibpBusy;
    hibpBtn.addEventListener("click", () => {
      void opts.onRunHibp();
    });
    hibpBar.append(hibpInfo, hibpBtn);
    body.append(hibpBar);

    /* Filter chips */
    const filters = el("div", "", "watchtower-filters");
    /** @type {Array<{id: "all"|"breached"|"two_fa"|"passwords"|"account", label: string, count: number}>} */
    const filterDefs = [
      { id: "all", label: "Toutes", count: totalAlerts },
      { id: "breached", label: "Fuites", count: Number(counts.breached || 0) },
      { id: "two_fa", label: "2FA dispo", count: Number(counts.two_fa_available || 0) },
      {
        id: "passwords",
        label: "Mots de passe",
        count: Number(counts.weak || 0) + Number(counts.reused || 0) + Number(counts.insecure_http || 0),
      },
      { id: "account", label: "Compte", count: Number(counts.account || 0) },
    ];
    for (const def of filterDefs) {
      const chip = el(
        "button",
        def.count > 0 && def.id !== "all" ? `${def.label} (${def.count})` : def.label,
        `watchtower-filter-chip${opts.filter === def.id ? " is-active" : ""}`,
      );
      chip.type = "button";
      chip.addEventListener("click", () => opts.onFilterChange(def.id));
      filters.append(chip);
    }
    body.append(filters);

    /* Filtered alerts */
    const allAlerts = Array.isArray(report.alerts) ? report.alerts : [];
    const filtered = allAlerts.filter((/** @type {any} */ a) => {
      if (opts.filter === "all") return true;
      if (opts.filter === "breached") return a.kind === "breached_password";
      if (opts.filter === "two_fa") return a.kind === "two_fa_available";
      if (opts.filter === "passwords") {
        return a.kind === "weak_password" || a.kind === "reused_password" || a.kind === "insecure_http";
      }
      if (opts.filter === "account") {
        return a.kind === "account_no_totp" || a.kind === "account_no_recovery_kit";
      }
      return true;
    });

    if (!filtered.length) {
      const empty = el("div", "", "watchtower-empty");
      empty.append(
        icon(ICONS.shield, 28),
        el("strong", totalAlerts === 0 ? "Aucune alerte active" : "Aucune alerte dans cette catégorie"),
        el(
          "p",
          totalAlerts === 0
            ? "Vos identifiants et la sécurité de vos comptes sont au vert."
            : "Choisissez un autre filtre ci-dessus pour consulter les autres alertes.",
        ),
      );
      body.append(empty);
    } else {
      const list = el("div", "", "watchtower-list");
      for (const alert of filtered) {
        const vis = severityVisual(alert.severity);
        const card = el("div", "", `watchtower-alert-card ${vis.tone}`);
        const mainBtn = el("button", "", "watchtower-alert-main");
        mainBtn.type = "button";
        const icEl = el("span", "", `watchtower-alert-icon ${vis.tone}`);
        icEl.append(icon(vis.ic, 15));
        const txt = el("div", "", "watchtower-alert-txt");
        txt.append(
          el("strong", alert.title || "Élément"),
          el("span", alert.detail || ""),
        );
        mainBtn.append(icEl, txt);
        mainBtn.addEventListener("click", () => opts.onOpenAlert(alert));

        const rowActs = el("div", "", "watchtower-alert-acts");
        if (alert.kind === "two_fa_available" && alert.action_url) {
          const extBtn = el("button", "", "btn-icon btn-icon-sm");
          extBtn.type = "button";
          extBtn.title = "Ouvrir la page d'activation 2FA du site";
          extBtn.setAttribute("aria-label", "Activer la 2FA");
          extBtn.append(icon(ICONS.externalLink, 13));
          extBtn.addEventListener("click", (ev) => {
            ev.stopPropagation();
            opts.onOpenExternal(alert.action_url);
          });
          rowActs.append(extBtn);
        }
        const ignBtn = el("button", "", "btn-icon btn-icon-sm");
        ignBtn.type = "button";
        ignBtn.title = "Ignorer cette alerte";
        ignBtn.setAttribute("aria-label", "Ignorer");
        ignBtn.append(icon(ICONS.close, 13));
        ignBtn.addEventListener("click", (ev) => {
          ev.stopPropagation();
          ignBtn.disabled = true;
          void opts.onDismissAlert(alert.key);
        });
        rowActs.append(ignBtn);

        card.append(mainBtn, rowActs);
        list.append(card);
      }
      body.append(list);
    }

    /* Footer: restore dismissed + MIT attribution */
    const foot = el("div", "", "watchtower-drawer-foot");
    const dismissedCount = Number(report.dismissed_count || 0);
    if (dismissedCount > 0) {
      const restoreBtn = el(
        "button",
        `Réafficher ${dismissedCount} alerte${dismissedCount > 1 ? "s" : ""} ignorée${dismissedCount > 1 ? "s" : ""}`,
        "watchtower-link-btn",
      );
      restoreBtn.type = "button";
      restoreBtn.addEventListener("click", () => {
        void opts.onRestoreAll();
      });
      foot.append(restoreBtn);
    }
    const domainCount = Number(opts.auditPayload?.tfa_domain_count || 0);
    foot.append(
      el(
        "span",
        `Annuaire 2FA hors ligne : 2FA Directory (2factorauth, MIT)${domainCount ? ` · ${domainCount.toLocaleString("fr-FR")} sites` : ""}`,
        "watchtower-attribution",
      ),
    );
    panel.append(head, tabs, body, foot);
  } else {
    /* Journal tab */
    if (opts.activityLoading) {
      const loading = el("div", "", "watchtower-empty");
      loading.append(el("p", "Chargement du journal chiffré…"));
      body.append(loading);
    } else if (!opts.activityEvents.length) {
      const empty = el("div", "", "watchtower-empty");
      empty.append(
        icon(ICONS.clock, 26),
        el("strong", "Journal vide"),
        el(
          "p",
          "Les déverrouillages, échecs, changements de mot de passe, exports et vérifications apparaîtront ici (chiffrés localement).",
        ),
      );
      body.append(empty);
    } else {
      const list = el("div", "", "watchtower-journal-list");
      for (const ev of opts.activityEvents) {
        const vis = activityVisual(ev.kind);
        const row = el("div", "", "watchtower-journal-row");
        const icBox = el("span", "", `watchtower-journal-icon ${vis.tone}`);
        icBox.append(icon(vis.ic, 14));
        const info = el("div", "", "watchtower-journal-info");
        const topLine = el("div", "", "watchtower-journal-top");
        topLine.append(
          el("strong", ev.title || "Événement"),
          el("span", formatRelativeFrench(Number(ev.created_at || 0)), "watchtower-journal-time"),
        );
        info.append(topLine);
        if (ev.detail) {
          info.append(el("p", ev.detail, "watchtower-journal-detail"));
        }
        if (opts.showAccountBadges && ev.account_name) {
          info.append(el("span", ev.account_name, "watchtower-journal-account"));
        }
        row.append(icBox, info);
        list.append(row);
      }
      body.append(list);
    }

    const foot = el("div", "", "watchtower-drawer-foot watchtower-drawer-foot-row");
    foot.append(el("span", "Stocké localement et chiffré (500 derniers événements)", "watchtower-attribution"));
    if (opts.activityEvents.length > 0) {
      const clearBtn = el("button", "Vider le journal", "watchtower-link-btn is-danger");
      clearBtn.type = "button";
      clearBtn.addEventListener("click", () => {
        void opts.onClearActivity();
      });
      foot.append(clearBtn);
    }
    panel.append(head, tabs, body, foot);
  }

  return panel;
}
