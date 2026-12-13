/**
 * Organism: Restore Wizard modal (from .lvbk file or P2P Guardian QR).
 */
import { createButton } from "../atoms/controls.js";
import { el, mountAtomic } from "../atoms/dom.js";
import { createModalShell } from "../molecules/modal-shell.js";

/**
 * @param {{
 *   defaultTargetPath: string,
 *   api: (req: Record<string, unknown>) => Promise<any>,
 *   showToast: (msg: string) => void,
 *   errorMessage: (err: unknown) => string,
 *   draw: () => Promise<void>,
 *   openRestored: (password: string, err: unknown) => Promise<boolean>,
 * }} ctx
 */
export function openRestoreBackupModal({
  defaultTargetPath,
  api,
  showToast,
  errorMessage,
  draw,
  openRestored,
}) {
  const { backdrop, modal, buildHeader, close } = createModalShell({
    id: "lv-restore-modal",
  });

  /** @type {"file" | "guardian"} */
  let sourceMode = "file";
  /** @type {"password" | "recovery"} */
  let unlockMode = "password";
  let pickedPath = "";
  let pickedMeta = "";

  const renderModal = () => {
    const head = buildHeader("Restaurer une sauvegarde");
    const body = el("div", "", "modal-body");

    const tabsRow = el("div", "", "actions-row");
    const fileTab = createButton(
      "Fichier .lvbk (iCloud / Drive / USB)",
      sourceMode === "file" ? "btn btn-primary btn-sm" : "btn btn-secondary btn-sm",
      () => {
        sourceMode = "file";
        renderModal();
      },
    );
    const guardTab = createButton(
      "Proche gardien P2P",
      sourceMode === "guardian" ? "btn btn-primary btn-sm" : "btn btn-secondary btn-sm",
      () => {
        sourceMode = "guardian";
        renderModal();
      },
    );
    tabsRow.append(fileTab, guardTab);
    body.append(tabsRow);

    /** @type {HTMLTextAreaElement | null} */
    let qrInput = null;
    if (sourceMode === "file") {
      const fileBox = el("div", "", "guardian-add-box");
      const pickBtn = createButton("Choisir un fichier .lvbk…", "btn btn-secondary btn-sm", async () => {
        try {
          const picked = await api({ cmd: "pick_backup_file" });
          if (picked?.path) {
            pickedPath = String(picked.path);
            pickedMeta = `LVBK v${picked.version || 1}${picked.has_recovery_slot ? " · code de récupération inclus" : ""}`;
            renderModal();
          }
        } catch (err) {
          showToast(errorMessage(err));
        }
      });
      const fileLabel = el(
        "p",
        pickedPath
          ? `${pickedPath}${pickedMeta ? ` (${pickedMeta})` : ""}`
          : "Aucun fichier sélectionné.",
        "sec-note",
      );
      fileBox.append(pickBtn, fileLabel);
      body.append(fileBox);
    } else {
      qrInput = document.createElement("textarea");
      qrInput.className = "input input-mono";
      qrInput.rows = 3;
      qrInput.placeholder = "Collez ici le code de restauration affiché par votre proche gardien…";
      body.append(qrInput);
    }

    const modeRow = el("div", "", "actions-row");
    const pwModeBtn = createButton(
      "Mot de passe maître",
      unlockMode === "password" ? "btn btn-primary btn-sm" : "btn btn-secondary btn-sm",
      () => {
        unlockMode = "password";
        renderModal();
      },
    );
    const recModeBtn = createButton(
      "Code de récupération (Kit d'urgence)",
      unlockMode === "recovery" ? "btn btn-primary btn-sm" : "btn btn-secondary btn-sm",
      () => {
        unlockMode = "recovery";
        renderModal();
      },
    );
    modeRow.append(pwModeBtn, recModeBtn);
    body.append(modeRow);

    /** @type {HTMLInputElement | null} */
    let passInput = null;
    /** @type {HTMLInputElement | null} */
    let recCodeInput = null;
    /** @type {HTMLInputElement | null} */
    let newPwInput = null;
    if (unlockMode === "password") {
      passInput = document.createElement("input");
      passInput.type = "password";
      passInput.className = "input";
      passInput.placeholder = "Mot de passe maître (ou phrase de sauvegarde)";
      body.append(passInput);
    } else {
      recCodeInput = document.createElement("input");
      recCodeInput.type = "text";
      recCodeInput.className = "input input-mono";
      recCodeInput.placeholder = "Code de récupération (LV-XXXX-XXXX-…)";
      newPwInput = document.createElement("input");
      newPwInput.type = "password";
      newPwInput.className = "input";
      newPwInput.placeholder = "Nouveau mot de passe maître (8 caractères min.)";
      body.append(recCodeInput, newPwInput);
    }

    const errBox = el("p", "", "gate-error");
    errBox.hidden = true;
    const submitBtn = createButton("Restaurer et ouvrir le coffre", "btn btn-primary", async () => {
      errBox.hidden = true;
      if (sourceMode === "file" && !pickedPath) {
        errBox.textContent = "Sélectionnez d'abord un fichier .lvbk.";
        errBox.hidden = false;
        return;
      }
      const qrText = qrInput ? qrInput.value.trim() : "";
      if (sourceMode === "guardian" && !qrText) {
        errBox.textContent = "Collez le code de restauration fourni par votre proche gardien.";
        errBox.hidden = false;
        return;
      }
      submitBtn.disabled = true;
      submitBtn.textContent = "Restauration en cours…";
      try {
        const authArgs =
          unlockMode === "password"
            ? { passphrase: passInput ? passInput.value : "" }
            : {
                recovery_code: recCodeInput ? recCodeInput.value.trim() : "",
                new_master_password: newPwInput ? newPwInput.value : "",
              };
        try {
          if (sourceMode === "file") {
            await api({
              cmd: "restore_backup_file",
              path: pickedPath,
              target_path: defaultTargetPath || undefined,
              ...authArgs,
            });
          } else {
            await api({
              cmd: "restore_from_guardian_qr",
              restore_qr: qrText,
              target_path: defaultTargetPath || undefined,
              ...authArgs,
            });
          }
        } catch (err) {
          // The restored vault keeps its 2FA code: asked once on this device, then it opens.
          const password = unlockMode === "password" ? authArgs.passphrase : authArgs.new_master_password;
          if (!(await openRestored(String(password || ""), err))) throw err;
        }
        close();
        showToast("Coffre restauré et ouvert.");
        await draw();
      } catch (err) {
        errBox.textContent = errorMessage(err);
        errBox.hidden = false;
        submitBtn.disabled = false;
        submitBtn.textContent = "Restaurer et ouvrir le coffre";
      }
    });

    body.append(errBox, submitBtn);
    mountAtomic(modal, [head, body]);
  };

  renderModal();
  document.body.append(backdrop);
}
