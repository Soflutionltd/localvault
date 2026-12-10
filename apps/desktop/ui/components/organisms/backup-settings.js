/**
 * Organism: Réglages > Sauvegarde (BYO Storage, Proches gardiens P2P, Kit d'urgence)
 * and the Guardian one-time restore QR modal.
 */
import { createButton } from "../atoms/controls.js";
import { el, formatBytes, formatUnix, mountAtomic } from "../atoms/dom.js";
import { createModalShell } from "../molecules/modal-shell.js";
import { createRecoveryRow, createSettingGroup } from "../molecules/rows.js";

/**
 * @param {{
 *   ownerLabel: string,
 *   payload: string,
 *   svg: string,
 *   api: (req: Record<string, unknown>) => Promise<any>,
 *   showToast: (msg: string) => void,
 *   errorMessage: (err: unknown) => string,
 * }} ctx
 */
export function openGuardianRestoreQrModal({
  ownerLabel,
  payload,
  svg,
  api,
  showToast,
  errorMessage,
}) {
  const { backdrop, body, close } = createModalShell({
    id: "lv-guardian-qr-modal",
    title: `Aider « ${ownerLabel} » à restaurer`,
  });

  body.append(
    el(
      "p",
      "Faites scanner ce code QR à usage unique (valable 10 minutes) depuis le nouvel appareil LocalVault de votre proche, ou copiez-lui le code texte. Le bloc transféré reste intégralement chiffré.",
      "sec-note",
    ),
  );
  const qrFrame = el("div", "", "pair-qr-frame guardian-qr-center");
  qrFrame.innerHTML = svg;
  const acts = el("div", "", "actions-row");
  const copyBtn = createButton("Copier le code de restauration", "btn btn-primary btn-sm", async () => {
    try {
      await api({ cmd: "copy", text: payload });
      showToast("Code de restauration gardien copié.");
    } catch (err) {
      showToast(errorMessage(err));
    }
  });
  const doneBtn = createButton("Fermer", "btn btn-secondary btn-sm", close);
  acts.append(copyBtn, doneBtn);
  body.append(qrFrame, acts);
  document.body.append(backdrop);
}

/** @type {string} */
let selectedBackupAccountId = "";

/**
 * @param {{
 *   pane: HTMLElement,
 *   status?: Record<string, any>,
 *   settings: Record<string, any>,
 *   api: (req: Record<string, unknown>) => Promise<any>,
 *   updateSettings: (patch: Record<string, unknown>) => Promise<any>,
 *   showToast: (msg: string) => void,
 *   errorMessage: (err: unknown) => string,
 *   draw: () => Promise<void>,
 *   makeSettingCheckBlock: (
 *     title: string,
 *     desc: string,
 *     checked: boolean,
 *     onChange: (checked: boolean) => void | Promise<void>
 *   ) => { wrap: HTMLElement },
 * }} ctx
 */
export function renderBackupSettingsPane({
  pane,
  status = {},
  settings,
  api,
  updateSettings,
  showToast,
  errorMessage,
  draw,
  makeSettingCheckBlock,
}) {
  const unlockedAccounts = (Array.isArray(status?.accounts) ? status.accounts : []).filter(
    (/** @type {any} */ a) => a && a.unlocked,
  );
  const preferredId =
    selectedBackupAccountId && unlockedAccounts.some((/** @type {any} */ a) => a.id === selectedBackupAccountId)
      ? selectedBackupAccountId
      : settings.active_account_id &&
          unlockedAccounts.some((/** @type {any} */ a) => a.id === settings.active_account_id)
        ? String(settings.active_account_id)
        : String(unlockedAccounts[0]?.id || "primary");
  selectedBackupAccountId = preferredId;
  const activeAccount = unlockedAccounts.find((/** @type {any} */ a) => a.id === selectedBackupAccountId);
  const targetAccountId = selectedBackupAccountId || undefined;

  if (unlockedAccounts.length > 1) {
    const accRow = el("div", "", "setting-row backup-account-row");
    accRow.append(el("span", "Compte ciblé (dossier Drive, gardiens et Kit PDF) :"));
    const accSel = document.createElement("select");
    accSel.className = "input input-compact";
    for (const acc of unlockedAccounts) {
      const opt = document.createElement("option");
      opt.value = String(acc.id);
      opt.textContent = `${acc.name || "Compte"}${acc.email ? ` (${acc.email})` : ""}`;
      opt.selected = acc.id === selectedBackupAccountId;
      accSel.append(opt);
    }
    accSel.addEventListener("change", () => {
      selectedBackupAccountId = accSel.value;
      draw().catch(() => {});
    });
    accRow.append(accSel);
    pane.append(accRow);
  }

  const statusBanner = el("div", "", "backup-status-banner");
  statusBanner.append(el("span", "Vérification de votre protection anti-vol…", "sec-note"));
  pane.append(statusBanner);

  /* 1. Stockage personnel (iCloud Drive, Google Drive, Dropbox, OneDrive, NAS / USB) */
  const storageGrp = createSettingGroup({
    title: "Stockage personnel chiffré (iCloud, Google Drive, Dropbox, NAS, clé USB)",
    description:
      "Aucun cloud LocalVault : choisissez un dossier synchronisé ou une clé USB dédié à ce compte. LocalVault y dépose automatiquement 5 snapshots tournants .lvbk chiffrés (Argon2id + XChaCha20-Poly1305) et vos deltas .lvdelta.",
  });
  const currentFolder = String(
    activeAccount && typeof activeAccount.sync_folder_path === "string"
      ? activeAccount.sync_folder_path
      : selectedBackupAccountId === "primary"
        ? settings.sync_folder_path || ""
        : "",
  ).trim();
  const folderStatus = el(
    "div",
    currentFolder
      ? `Dossier actif : ${currentFolder}`
      : "Aucun dossier configuré pour ce compte (aucune copie hors appareil).",
    `byo-sync-status${currentFolder ? " is-active" : ""}`,
  );
  const providerRow = el("div", "", "byo-sync-providers");

  /** @param {string} nextPath @param {string} [label] */
  async function applyBackupFolder(nextPath, label) {
    try {
      await api({ cmd: "set_sync_folder", path: nextPath, account_id: targetAccountId });
      if (nextPath) {
        await api({ cmd: "run_auto_backup", account_id: targetAccountId }).catch(() => {});
        showToast(`Sauvegarde automatique ${label || "dossier"} activée.`);
      } else {
        showToast("Dossier de sauvegarde désactivé pour ce compte.");
      }
      await draw();
    } catch (err) {
      showToast(errorMessage(err));
    }
  }

  const pickBtn = createButton("Choisir un dossier / clé USB…", "btn btn-secondary btn-sm", async () => {
    try {
      const picked = await api({
        cmd: "pick_sync_folder",
        initial_dir: currentFolder || undefined,
      });
      if (picked?.path) {
        await applyBackupFolder(String(picked.path), "dossier personnalisé");
      }
    } catch (err) {
      showToast(errorMessage(err));
    }
  });
  providerRow.append(pickBtn);

  if (currentFolder) {
    const backupNowBtn = createButton("Sauvegarder maintenant", "btn btn-primary btn-sm", async () => {
      backupNowBtn.disabled = true;
      backupNowBtn.textContent = "Sauvegarde…";
      try {
        const res = await api({ cmd: "run_auto_backup", account_id: targetAccountId });
        showToast(`Snapshot écrit : ${res?.entry?.filename || ".lvbk"}`);
        await loadBackupStatus();
      } catch (err) {
        showToast(errorMessage(err));
      } finally {
        backupNowBtn.disabled = false;
        backupNowBtn.textContent = "Sauvegarder maintenant";
      }
    });
    const disableBtn = createButton("Désactiver", "btn btn-secondary btn-sm", () =>
      applyBackupFolder("", ""),
    );
    providerRow.append(backupNowBtn, disableBtn);
  }

  const autoBackupToggle = makeSettingCheckBlock(
    "Sauvegarde automatique .lvbk à chaque modification (rotation 5 snapshots)",
    "Garde les 5 derniers snapshots immuables pour protéger contre une suppression accidentelle.",
    settings.auto_backup_enabled !== false,
    async (checked) => {
      await updateSettings({ auto_backup_enabled: checked });
      if (checked && currentFolder) {
        await api({ cmd: "run_auto_backup", account_id: targetAccountId }).catch(() => {});
      }
      await loadBackupStatus();
    },
  );

  const snapshotsList = el("div", "", "recovery-list");
  storageGrp.append(folderStatus, providerRow, autoBackupToggle.wrap, snapshotsList);
  pane.append(storageGrp);

  /* 2. Proches gardiens en P2P (zéro cloud) */
  const guardianGrp = createSettingGroup({
    title: "Proches gardiens en P2P (zéro cloud)",
    description:
      "Confiez une copie chiffrée et rembourrée (.lvbk) à un proche qui utilise LocalVault. Il ne peut rien lire (ni titres, ni sites, ni nombre d'entrées). Après un vol total, scannez son QR pour tout récupérer.",
  });
  const myCardRow = el("div", "", "actions-row");
  const copyMyCardBtn = createButton("Copier ma carte d'identité", "btn btn-secondary btn-sm", async () => {
    try {
      const res = await api({ cmd: "identity_card", account_id: targetAccountId });
      await api({ cmd: "copy", text: String(res?.card || "") });
      showToast(
        "Carte d'identité copiée : envoyez-la au proche qui souhaite vous choisir comme gardien.",
      );
    } catch (err) {
      showToast(errorMessage(err));
    }
  });
  const pushGuardiansBtn = createButton(
    "Mettre à jour mes gardiens",
    "btn btn-secondary btn-sm",
    async () => {
      pushGuardiansBtn.disabled = true;
      try {
        const res = await api({ cmd: "push_guardians", account_id: targetAccountId });
        const list = Array.isArray(res?.results) ? res.results : [];
        const okCount = list.filter((/** @type {any} */ r) => r.ok).length;
        showToast(`${okCount}/${list.length} proche(s) gardien(s) mis à jour.`);
        await loadBackupStatus();
      } catch (err) {
        showToast(errorMessage(err));
      } finally {
        pushGuardiansBtn.disabled = false;
      }
    },
  );
  myCardRow.append(copyMyCardBtn, pushGuardiansBtn);

  const addGuardianForm = el("div", "", "guardian-add-box");
  const guardianNameInput = document.createElement("input");
  guardianNameInput.type = "text";
  guardianNameInput.className = "input";
  guardianNameInput.placeholder = "Nom du proche (ex. Conjoint, Associé, Ami…)";
  const guardianCardInput = document.createElement("textarea");
  guardianCardInput.className = "input input-mono";
  guardianCardInput.rows = 2;
  guardianCardInput.placeholder = "Collez ici la carte d'identité LocalVault de votre proche…";
  const guardianErr = el("p", "", "gate-error");
  guardianErr.hidden = true;
  const enrollGuardianBtn = createButton("Ajouter ce proche gardien", "btn btn-primary btn-sm", async () => {
    const card = guardianCardInput.value.trim();
    if (!card) return;
    guardianErr.hidden = true;
    enrollGuardianBtn.disabled = true;
    try {
      const res = await api({
        cmd: "enroll_guardian",
        account_id: targetAccountId,
        card,
        label: guardianNameInput.value.trim(),
      });
      guardianNameInput.value = "";
      guardianCardInput.value = "";
      if (res?.push?.ok) {
        showToast("Proche gardien ajouté et sauvegarde chiffrée déposée.");
      } else {
        showToast("Proche gardien ajouté (le dépôt partira dès qu'il sera en ligne).");
      }
      await loadBackupStatus();
    } catch (err) {
      guardianErr.textContent = errorMessage(err);
      guardianErr.hidden = false;
    } finally {
      enrollGuardianBtn.disabled = false;
    }
  });
  addGuardianForm.append(guardianNameInput, guardianCardInput, guardianErr, enrollGuardianBtn);

  const myGuardiansList = el("div", "", "recovery-list");
  const guardedVaultsTitle = el(
    "h4",
    "Coffres de proches que j'héberge (chiffrés, illisibles)",
    "sub-heading",
  );
  const guardedVaultsList = el("div", "", "recovery-list");

  guardianGrp.append(
    myCardRow,
    addGuardianForm,
    el("h4", "Mes proches gardiens", "sub-heading"),
    myGuardiansList,
    guardedVaultsTitle,
    guardedVaultsList,
  );
  pane.append(guardianGrp);

  /* 3. Kit d'urgence PDF */
  const kitGrp = createSettingGroup({
    title: "Kit d'urgence PDF (vol total + oubli du mot de passe)",
    description:
      "Génère un document PDF A4 officiel contenant votre clé de récupération 160 bits (QR code vectoriel + texte), votre adresse e-mail locale, l'emplacement de votre dossier chiffré et vos proches gardiens. Votre mot de passe maître n'est jamais écrit dedans.",
  });
  const kitCodeInput = document.createElement("input");
  kitCodeInput.type = "text";
  kitCodeInput.className = "input input-mono";
  kitCodeInput.placeholder =
    "Code de récupération existant (LV-…) ou laissez vide pour en générer un";
  const kitBtn = createButton("Télécharger le Kit d'urgence (.pdf)", "btn btn-primary btn-sm", async () => {
    kitBtn.disabled = true;
    try {
      let code = kitCodeInput.value.trim();
      if (!code) {
        const gen = await api({ cmd: "create_recovery_code", account_id: targetAccountId });
        code = String(gen?.code || "");
        kitCodeInput.value = code;
        await api({ cmd: "run_auto_backup", account_id: targetAccountId }).catch(() => {});
      }
      const exported = await api({
        cmd: "export_emergency_kit",
        account_id: targetAccountId,
        recovery_code: code,
      });
      if (!exported?.cancelled && exported?.path) {
        showToast(`Kit d'urgence enregistré : ${exported.path}`);
      }
      await loadBackupStatus();
    } catch (err) {
      showToast(errorMessage(err));
    } finally {
      kitBtn.disabled = false;
    }
  });
  kitGrp.append(kitCodeInput, kitBtn);
  pane.append(kitGrp);

  /* Detect cloud providers */
  /** @param {string} folder @param {string} root */
  const isFolderInsideRoot = (folder, root) => {
    const cleanFolder = String(folder || "").replace(/\/+$/, "");
    const cleanRoot = String(root || "").replace(/\/+$/, "");
    if (!cleanFolder || !cleanRoot) return false;
    return cleanFolder === cleanRoot || cleanFolder.startsWith(`${cleanRoot}/`);
  };

  api({ cmd: "detect_cloud_folders" })
    .then((res) => {
      const list = Array.isArray(res?.providers) ? res.providers : [];
      for (const prov of list) {
        const rootDir = String(prov?.root || prov?.path || "").trim();
        if (!rootDir || !prov?.label) continue;
        const label = String(prov.label);
        const isCurrent =
          isFolderInsideRoot(currentFolder, rootDir) || currentFolder === String(prov.path || "");
        const btn = createButton(
          isCurrent ? `✓ ${label}…` : `${label}…`,
          isCurrent ? "btn btn-primary btn-sm" : "btn btn-secondary btn-sm",
          async () => {
            try {
              const picked = await api({
                cmd: "pick_sync_folder",
                initial_dir: isCurrent ? currentFolder : rootDir,
                title: `Choisir un dossier sur ${label}`,
              });
              if (picked?.path) {
                await applyBackupFolder(String(picked.path), label);
              }
            } catch (err) {
              showToast(errorMessage(err));
            }
          },
        );
        btn.title = isCurrent
          ? `Changer de dossier sur ${label}`
          : `Choisir un dossier sur ${label}`;
        providerRow.insertBefore(btn, pickBtn);
      }
    })
    .catch(() => {});

  const loadBackupStatus = async () => {
    try {
      const info = await api({ cmd: "backup_status", account_id: targetAccountId });
      const snapshots = Array.isArray(info?.snapshots) ? info.snapshots : [];
      const guardians = Array.isArray(info?.guardians) ? info.guardians : [];
      const guarded = Array.isArray(info?.guarded_vaults) ? info.guarded_vaults : [];
      const isProtected = Boolean(info?.protected);

      statusBanner.className = `backup-status-banner ${isProtected ? "is-ok" : "is-warn"}`;
      mountAtomic(statusBanner, [
        el(
          "strong",
          isProtected ? "Protection anti-vol active" : "Aucune sauvegarde hors appareil configurée",
        ),
        el(
          "span",
          isProtected
            ? `${snapshots.length} snapshot(s) .lvbk · ${guardians.length} proche(s) gardien(s) · Kit de récupération ${info?.has_recovery_code ? "prêt" : "non créé"}`
            : "En cas de vol de tous vos appareils, choisissez iCloud Drive / Google Drive / clé USB ou ajoutez un proche gardien ci-dessous.",
          "sec-note",
        ),
      ]);

      mountAtomic(
        snapshotsList,
        snapshots.length === 0
          ? [
              el(
                "p",
                currentFolder
                  ? "Aucun snapshot .lvbk écrit pour l'instant. Cliquez « Sauvegarder maintenant »."
                  : "Sélectionnez un dossier ci-dessus pour activer la rotation de 5 snapshots .lvbk.",
                "sec-note",
              ),
            ]
          : snapshots.map((/** @type {any} */ snap) =>
              createRecoveryRow({
                title: String(snap.filename || "localvault.lvbk"),
                subtitle: `${formatBytes(Number(snap.size_bytes || 0))} · ${formatUnix(Number(snap.modified_unix || 0))}`,
              }),
            ),
      );

      mountAtomic(
        myGuardiansList,
        guardians.length === 0
          ? [el("p", "Aucun proche gardien ajouté.", "sec-note")]
          : guardians.map((/** @type {any} */ g) => {
              const sub = g.last_pushed_unix
                ? `Dernier dépôt : ${formatUnix(Number(g.last_pushed_unix))} (${formatBytes(Number(g.last_blob_bytes || 0))})`
                : g.last_error
                  ? `En attente (${g.last_error})`
                  : "En attente du premier dépôt";
              const revokeBtn = createButton("Révoquer", "btn btn-danger btn-sm", async () => {
                const ok = window.confirm(
                  `Révoquer le proche gardien « ${g.label || g.device_name} » et supprimer votre copie chiffrée chez lui ?`,
                );
                if (!ok) return;
                revokeBtn.disabled = true;
                try {
                  await api({
                    cmd: "revoke_guardian",
                    account_id: targetAccountId,
                    endpoint_id: String(g.endpoint_id),
                  });
                  showToast("Proche gardien révoqué.");
                  await loadBackupStatus();
                } catch (err) {
                  showToast(errorMessage(err));
                  revokeBtn.disabled = false;
                }
              });
              return createRecoveryRow({
                title: `${g.label || g.device_name} (${g.device_name})`,
                subtitle: sub,
                actions: [revokeBtn],
              });
            }),
      );

      mountAtomic(
        guardedVaultsList,
        guarded.length === 0
          ? [el("p", "Vous n'hébergez actuellement aucune sauvegarde de proche.", "sec-note")]
          : guarded.map((/** @type {any} */ item) => {
              const helpBtn = createButton(
                "Aider à restaurer (QR)",
                "btn btn-primary btn-sm",
                async () => {
                  helpBtn.disabled = true;
                  try {
                    const qr = await api({
                      cmd: "create_guardian_restore_qr",
                      account_id: targetAccountId,
                      owner_ed25519_hex: String(item.owner_ed25519_hex),
                    });
                    openGuardianRestoreQrModal({
                      ownerLabel: String(item.owner_label || "Proche"),
                      payload: String(qr?.payload || ""),
                      svg: String(qr?.svg || ""),
                      api,
                      showToast,
                      errorMessage,
                    });
                  } catch (err) {
                    showToast(errorMessage(err));
                  } finally {
                    helpBtn.disabled = false;
                  }
                },
              );
              const delBtn = createButton("Supprimer", "btn btn-secondary btn-sm", async () => {
                const ok = window.confirm(
                  `Supprimer la sauvegarde chiffrée hébergée pour « ${item.owner_label} » ?`,
                );
                if (!ok) return;
                try {
                  await api({
                    cmd: "delete_guarded_vault",
                    account_id: targetAccountId,
                    owner_ed25519_hex: String(item.owner_ed25519_hex),
                  });
                  showToast("Sauvegarde hébergée supprimée.");
                  await loadBackupStatus();
                } catch (err) {
                  showToast(errorMessage(err));
                }
              });
              return createRecoveryRow({
                title: String(item.owner_label || "Proche LocalVault"),
                subtitle: `${formatBytes(Number(item.size_bytes || 0))} · mis à jour le ${formatUnix(Number(item.updated_unix || 0))}`,
                actions: [helpBtn, delBtn],
              });
            }),
      );
    } catch (err) {
      statusBanner.replaceChildren(el("span", errorMessage(err), "gate-error"));
    }
  };

  loadBackupStatus().catch(() => {});
}
