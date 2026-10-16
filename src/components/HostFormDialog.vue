<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { hasOpenPopup, useDialogFocus } from "../composables/dialogFocus";

import { api } from "../api/client";
import { pickExecutable } from "../api/dialog";
import { toDaemonError, type DaemonError } from "../api/errors";
import type { Host, HostSecretKind, SshAuthMethod } from "../api/generated";
import { useHostsStore } from "../stores/hosts";
import { useUiStore } from "../stores/ui";
import SecretToggle from "./SecretToggle.vue";
import TagsInput from "./TagsInput.vue";
import SelectMenu from "./SelectMenu.vue";

const MAX_NAME_CHARS = 100;
const MAX_ADDRESS_CHARS = 255;
const MAX_USERNAME_CHARS = 100;
const MAX_GROUP_CHARS = 50;
const MAX_TAGS = 20;
const MAX_TAG_CHARS = 50;
const MAX_SUDO_SECRET_CHARS = 256;

const props = defineProps<{ open: boolean; host: Host | null }>();
const emit = defineEmits<{ close: []; saved: [Host] }>();

const hosts = useHostsStore();
const ui = useUiStore();

const name = ref("");
const address = ref("");
const port = ref(22);
const username = ref("");
const authMethod = ref<SshAuthMethod>("password");

const AUTH_OPTIONS: { value: SshAuthMethod; label: string }[] = [
  { value: "password", label: "密码" },
  { value: "privateKey", label: "私钥" },
];
const privateKeyPath = ref("");
const group = ref("");
const tags = ref<string[]>([]);
const secret = ref("");
const clearSecret = ref(false);
const sudoSecret = ref("");
const clearSudoSecret = ref(false);
const submitting = ref(false);
const forgettingKey = ref(false);
const failure = ref<DaemonError | null>(null);
const touched = ref(false);
const shown = ref<Set<HostSecretKind>>(new Set());
/** Kinds already fetched from the credential store, so a re-show is free. */
const fetched = ref<Set<HostSecretKind>>(new Set());
const revealing = ref<HostSecretKind | null>(null);

const isEdit = computed(() => props.host !== null);
const title = computed(() => (isEdit.value ? "编辑主机" : "新增主机"));
const secretLabel = computed(() => (authMethod.value === "password" ? "密码" : "私钥口令"));
const secretHint = computed(() => {
  if (isEdit.value && props.host?.hasSecret === true) {
    return "留空保持已存的凭据不变；点眼睛可以从系统凭据库里取出来看。";
  }
  return authMethod.value === "password"
    ? "密码保存在系统凭据库中。"
    : "私钥有口令时填写；同样保存在系统凭据库中。";
});

/** Root needs no sudo; the field stays available in case the name is a mistake. */
const isRootLogin = computed(() => username.value.trim() === "root");
const sudoHint = computed(() => {
  if (isRootLogin.value) {
    return "以 root 登录时不需要 sudo 密码。";
  }
  if (isEdit.value && props.host?.hasSudoSecret === true) {
    return "留空保持已存的 sudo 密码不变；点眼睛可以取出来看，保存后已连着的会话下次刷新就会用上。";
  }
  return "可选。登录用户自身权限不够时（读取容器名称和镜像、重启容器、结束 root 的进程），守护进程用它执行 sudo。同样只存在系统凭据库中。";
});

/** Existing groups feed the datalist so naming stays consistent. */
const knownGroups = computed(() => {
  const groups = new Set<string>();
  for (const host of hosts.items) {
    if (host.group !== "") {
      groups.add(host.group);
    }
  }
  return [...groups].sort((left, right) => left.localeCompare(right));
});

/** Client-side rules mirror the daemon limits so users get instant feedback. */
const localErrors = computed(() => {
  const errors: Record<string, string> = {};
  if (name.value.trim() === "") {
    errors["name"] = "请填写主机名称";
  } else if (name.value.trim().length > MAX_NAME_CHARS) {
    errors["name"] = `名称最多 ${MAX_NAME_CHARS} 个字符`;
  }
  if (address.value.trim() === "") {
    errors["address"] = "请填写主机地址";
  } else if (address.value.trim().length > MAX_ADDRESS_CHARS) {
    errors["address"] = `地址最多 ${MAX_ADDRESS_CHARS} 个字符`;
  }
  if (!Number.isInteger(port.value) || port.value < 1 || port.value > 65535) {
    errors["port"] = "端口必须在 1 到 65535 之间";
  }
  if (username.value.trim() === "") {
    errors["username"] = "请填写登录用户名";
  } else if (username.value.trim().length > MAX_USERNAME_CHARS) {
    errors["username"] = `用户名最多 ${MAX_USERNAME_CHARS} 个字符`;
  }
  if (authMethod.value === "privateKey" && privateKeyPath.value.trim() === "") {
    errors["privateKeyPath"] = "私钥认证需要选择私钥文件";
  }
  if (group.value.trim().length > MAX_GROUP_CHARS) {
    errors["group"] = `分组最多 ${MAX_GROUP_CHARS} 个字符`;
  }
  if (tags.value.length > MAX_TAGS) {
    errors["tags"] = `最多 ${MAX_TAGS} 个标签`;
  }
  if (sudoSecret.value.length > MAX_SUDO_SECRET_CHARS) {
    errors["sudoSecret"] = `sudo 密码最多 ${MAX_SUDO_SECRET_CHARS} 个字符`;
  } else if (/[\p{Cc}]/u.test(sudoSecret.value)) {
    // It is handed to `sudo -S` as one line; a line break could never work.
    errors["sudoSecret"] = "sudo 密码不能包含换行或控制字符";
  }
  return errors;
});

const serverField = computed(() => failure.value?.field ?? null);

function errorFor(field: string): string | null {
  if (touched.value && localErrors.value[field] !== undefined) {
    return localErrors.value[field] ?? null;
  }
  if (serverField.value === field && failure.value !== null) {
    return failure.value.message;
  }
  return null;
}

const isValid = computed(() => Object.keys(localErrors.value).length === 0);
const generalError = computed(() => {
  const error = failure.value;
  if (error === null) {
    return null;
  }
  const known = [
    "name",
    "address",
    "port",
    "username",
    "privateKeyPath",
    "group",
    "tags",
    "secret",
    "sudoSecret",
  ];
  return error.field !== undefined && known.includes(error.field) ? null : error.message;
});

function reset(): void {
  const host = props.host;
  name.value = host?.name ?? "";
  address.value = host?.address ?? "";
  port.value = host?.port ?? 22;
  username.value = host?.username ?? "";
  authMethod.value = host?.authMethod ?? "password";
  privateKeyPath.value = host?.privateKeyPath ?? "";
  group.value = host?.group ?? "";
  tags.value = host === null ? [] : [...host.tags];
  secret.value = "";
  clearSecret.value = false;
  sudoSecret.value = "";
  clearSudoSecret.value = false;
  failure.value = null;
  touched.value = false;
  submitting.value = false;
  forgettingKey.value = false;
  shown.value = new Set();
  fetched.value = new Set();
  revealing.value = null;
}

function isShown(kind: HostSecretKind): boolean {
  return shown.value.has(kind);
}

/**
 * Unmasks one secret field, fetching the stored value the first time.
 *
 * A stored secret is not in the form until it is asked for, so the first
 * reveal pulls it out of the credential store and drops it into the input;
 * from there it edits like anything else the operator typed. Whatever is
 * already in the field wins — a half-typed replacement must not be lost.
 */
async function toggleReveal(kind: HostSecretKind): Promise<void> {
  const next = new Set(shown.value);
  if (next.has(kind)) {
    next.delete(kind);
    shown.value = next;
    return;
  }
  next.add(kind);
  shown.value = next;

  const host = props.host;
  const hostId = host?.id ?? null;
  const field = kind === "login" ? secret : sudoSecret;
  const stored = kind === "login" ? host?.hasSecret : host?.hasSudoSecret;
  if (host === null || hostId === null || stored !== true || field.value !== "" || fetched.value.has(kind)) {
    return;
  }
  revealing.value = kind;
  failure.value = null;
  try {
    const result = await api.revealHostSecret({ hostId, kind });
    // Dialog closed or switched host while the reveal was in flight: drop the secret.
    if (!props.open || props.host?.id !== hostId) {
      return;
    }
    fetched.value = new Set(fetched.value).add(kind);
    field.value = result.secret ?? "";
  } catch (caught) {
    if (!props.open || props.host?.id !== hostId) {
      return;
    }
    failure.value = toDaemonError(caught);
    const rolled = new Set(shown.value);
    rolled.delete(kind);
    shown.value = rolled;
  } finally {
    if (revealing.value === kind) {
      revealing.value = null;
    }
  }
}

/* Only on the way in; resetting on close would blank fields mid-fade. */
watch(
  () => [props.open, props.host],
  () => {
    if (props.open) {
      reset();
      window.setTimeout(() => {
        document.getElementById("host-name")?.focus();
      }, 0);
    }
  },
  { immediate: true },
);

async function browseKey(): Promise<void> {
  const selected = await pickExecutable(privateKeyPath.value);
  if (selected !== null) {
    privateKeyPath.value = selected;
    failure.value = null;
  }
}

/**
 * Retires the fingerprint recorded on first connect.
 *
 * The next connection records whatever the server presents, which is what a
 * rebuilt machine needs; until then it is refused as a possible impostor.
 */
async function forgetKey(): Promise<void> {
  const host = props.host;
  if (host === null || forgettingKey.value) {
    return;
  }
  forgettingKey.value = true;
  failure.value = null;
  try {
    const result = await api.forgetHostKey({ hostId: host.id });
    ui.notify(
      "success",
      result.forgotten
        ? `已忘记「${host.name}」的主机密钥`
        : `「${host.name}」本来就没有记住的主机密钥`,
      result.forgotten ? "下次连接会重新记录服务器出示的指纹。" : undefined,
    );
  } catch (caught) {
    failure.value = toDaemonError(caught);
  } finally {
    forgettingKey.value = false;
  }
}

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function focusablesIn(root: HTMLElement | null): HTMLElement[] {
  if (root === null) {
    return [];
  }
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)].filter(
    (el) => !el.hasAttribute("disabled") && el.tabIndex !== -1,
  );
}

const dialogRoot = ref<HTMLFormElement | null>(null);

function requestClose(): void {
  if (submitting.value) {
    return;
  }
  emit("close");
}

function onKeydown(event: KeyboardEvent): void {
  if (!props.open) {
    return;
  }
  if (event.key === "Escape") {
    // An open SelectMenu takes this Esc; the dialog closes on the next one.
    if (hasOpenPopup(dialogRoot.value)) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (!submitting.value) {
      requestClose();
    }
    return;
  }
  if (submitting.value || event.key !== "Tab") {
    return;
  }
  const items = focusablesIn(dialogRoot.value);
  if (items.length === 0) {
    return;
  }
  const first = items[0];
  const last = items[items.length - 1];
  const active = document.activeElement;
  if (event.shiftKey) {
    if (active === first || (active instanceof Node && !dialogRoot.value?.contains(active))) {
      event.preventDefault();
      last?.focus();
    }
  } else if (active === last || (active instanceof Node && !dialogRoot.value?.contains(active))) {
    event.preventDefault();
    first?.focus();
  }
}

onMounted(() => document.addEventListener("keydown", onKeydown, true));
onBeforeUnmount(() => document.removeEventListener("keydown", onKeydown, true));

async function submit(): Promise<void> {
  touched.value = true;
  if (!isValid.value || submitting.value) {
    return;
  }
  submitting.value = true;
  failure.value = null;
  const shared = {
    name: name.value.trim(),
    address: address.value.trim(),
    port: port.value,
    username: username.value.trim(),
    authMethod: authMethod.value,
    privateKeyPath: authMethod.value === "privateKey" ? privateKeyPath.value.trim() : null,
    group: group.value.trim(),
    tags: [...tags.value],
    secret: secret.value === "" ? null : secret.value,
    sudoSecret: sudoSecret.value === "" ? null : sudoSecret.value,
  };
  try {
    const host =
      props.host === null
        ? await hosts.create(shared)
        : await hosts.update({
            hostId: props.host.id,
            ...shared,
            clearSecret: clearSecret.value,
            clearSudoSecret: clearSudoSecret.value,
          });
    emit("saved", host);
    emit("close");
  } catch (caught) {
    failure.value = toDaemonError(caught);
  } finally {
    submitting.value = false;
  }
}

// This dialog focuses its own field and traps Tab; also hand focus back to
// the control that opened it.
useDialogFocus({ isOpen: () => props.open, root: dialogRoot, trap: false, initialFocus: false });
</script>

<template>
  <Transition name="dialog">
    <div v-if="open" class="overlay" @click.self="requestClose">
      <form
        ref="dialogRoot"
        class="dialog card"
        role="dialog"
        aria-modal="true"
        :aria-label="title"
        @submit.prevent="submit"
      >
        <h2>{{ title }}</h2>

        <div class="field">
          <label for="host-name">名称</label>
          <input
            id="host-name"
            v-model="name"
            class="input"
            type="text"
            :maxlength="MAX_NAME_CHARS"
            :aria-invalid="errorFor('name') !== null"
            aria-describedby="host-name-error"
          />
          <p v-if="errorFor('name')" id="host-name-error" class="field-error">
            {{ errorFor("name") }}
          </p>
        </div>

        <div class="pair">
          <div class="field">
            <label for="host-address">地址</label>
            <input
              id="host-address"
              v-model="address"
              class="input mono"
              type="text"
              spellcheck="false"
              placeholder="IP 或域名"
              :maxlength="MAX_ADDRESS_CHARS"
              :aria-invalid="errorFor('address') !== null"
              aria-describedby="host-address-error"
            />
            <p v-if="errorFor('address')" id="host-address-error" class="field-error">
              {{ errorFor("address") }}
            </p>
          </div>
          <div class="field port-field">
            <label for="host-port">端口</label>
            <input
              id="host-port"
              v-model.number="port"
              class="input mono"
              type="number"
              min="1"
              max="65535"
              :aria-invalid="errorFor('port') !== null"
              aria-describedby="host-port-error"
            />
            <p v-if="errorFor('port')" id="host-port-error" class="field-error">
              {{ errorFor("port") }}
            </p>
          </div>
        </div>

        <div class="pair">
          <div class="field">
            <label for="host-username">用户名</label>
            <input
              id="host-username"
              v-model="username"
              class="input mono"
              type="text"
              spellcheck="false"
              :maxlength="MAX_USERNAME_CHARS"
              :aria-invalid="errorFor('username') !== null"
              aria-describedby="host-username-error"
            />
            <p v-if="errorFor('username')" id="host-username-error" class="field-error">
              {{ errorFor("username") }}
            </p>
          </div>
          <div class="field">
            <label for="host-auth">认证方式</label>
            <SelectMenu id="host-auth" v-model="authMethod" :options="AUTH_OPTIONS" />
          </div>
        </div>

        <div v-if="authMethod === 'privateKey'" class="field">
          <label for="host-key">私钥文件</label>
          <div class="row">
            <input
              id="host-key"
              v-model="privateKeyPath"
              class="input mono"
              type="text"
              spellcheck="false"
              placeholder="OpenSSH 格式私钥路径"
              :aria-invalid="errorFor('privateKeyPath') !== null"
              aria-describedby="host-key-error"
            />
            <button type="button" class="button" @click="browseKey">选择文件…</button>
          </div>
          <p v-if="errorFor('privateKeyPath')" id="host-key-error" class="field-error">
            {{ errorFor("privateKeyPath") }}
          </p>
        </div>

        <div class="field">
          <label for="host-secret">{{ secretLabel }}</label>
          <div class="secret-field">
            <input
              id="host-secret"
              v-model="secret"
              class="input"
              :type="isShown('login') ? 'text' : 'password'"
              autocomplete="new-password"
              :placeholder="isEdit && host?.hasSecret ? '留空保持不变' : ''"
              :aria-invalid="errorFor('secret') !== null"
              aria-describedby="host-secret-hint"
            />
            <SecretToggle
              :shown="isShown('login')"
              :revealing="revealing === 'login'"
              :show-label="`显示${secretLabel}`"
              :hide-label="`隐藏${secretLabel}`"
              @toggle="toggleReveal('login')"
            />
          </div>
          <p v-if="errorFor('secret')" class="field-error">{{ errorFor("secret") }}</p>
          <p v-else id="host-secret-hint" class="field-hint">{{ secretHint }}</p>
          <label v-if="isEdit && host?.hasSecret" class="clear-secret">
            <input v-model="clearSecret" type="checkbox" />
            <span>清除已保存的凭据</span>
          </label>
        </div>

        <div class="field">
          <label for="host-sudo-secret">sudo 密码</label>
          <div class="secret-field">
            <input
              id="host-sudo-secret"
              v-model="sudoSecret"
              class="input"
              :type="isShown('sudo') ? 'text' : 'password'"
              autocomplete="new-password"
              :maxlength="MAX_SUDO_SECRET_CHARS"
              :placeholder="isEdit && host?.hasSudoSecret ? '留空保持不变' : '可选'"
              :aria-invalid="errorFor('sudoSecret') !== null"
              aria-describedby="host-sudo-secret-hint"
            />
            <SecretToggle
              :shown="isShown('sudo')"
              :revealing="revealing === 'sudo'"
              show-label="显示 sudo 密码"
              hide-label="隐藏 sudo 密码"
              @toggle="toggleReveal('sudo')"
            />
          </div>
          <p v-if="errorFor('sudoSecret')" class="field-error">{{ errorFor("sudoSecret") }}</p>
          <p v-else id="host-sudo-secret-hint" class="field-hint">{{ sudoHint }}</p>
          <label v-if="isEdit && host?.hasSudoSecret" class="clear-secret">
            <input v-model="clearSudoSecret" type="checkbox" />
            <span>清除已保存的 sudo 密码</span>
          </label>
        </div>

        <div class="pair">
          <div class="field">
            <label for="host-group">分组</label>
            <input
              id="host-group"
              v-model="group"
              class="input"
              type="text"
              list="host-group-options"
              :maxlength="MAX_GROUP_CHARS"
              :aria-invalid="errorFor('group') !== null"
            />
            <datalist id="host-group-options">
              <option v-for="known in knownGroups" :key="known" :value="known" />
            </datalist>
            <p v-if="errorFor('group')" class="field-error">{{ errorFor("group") }}</p>
          </div>
          <div class="field">
            <label for="host-tags">标签</label>
            <TagsInput
              id="host-tags"
              v-model="tags"
              :max-tags="MAX_TAGS"
              :max-tag-length="MAX_TAG_CHARS"
              :invalid="errorFor('tags') !== null"
              described-by="host-tags-error"
            />
            <p v-if="errorFor('tags')" id="host-tags-error" class="field-error">
              {{ errorFor("tags") }}
            </p>
          </div>
        </div>

        <div v-if="isEdit" class="field">
          <span class="field-label">主机密钥</span>
          <button
            type="button"
            class="button forget-key"
            :disabled="forgettingKey"
            @click="forgetKey"
          >
            {{ forgettingKey ? "清除中…" : "忘记已记住的主机密钥" }}
          </button>
          <p class="field-hint">
            首次连接时记下的服务器密钥指纹与本次不符时会拒绝连接。确认这台机器是重装或换过密钥后，
            清掉记录才能重新连上——若不是你自己换的，这可能是中间人攻击。
          </p>
        </div>

        <p v-if="generalError" class="field-error" role="alert">{{ generalError }}</p>

        <div class="actions">
          <button type="button" class="button" :disabled="submitting" @click="requestClose">
            取消
          </button>
          <button type="submit" class="button button--primary" :disabled="submitting">
            {{ submitting ? "保存中…" : "保存" }}
          </button>
        </div>
      </form>
    </div>
  </Transition>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  z-index: 50;
  display: grid;
  place-items: center;
  padding: var(--space-4);
  background: var(--overlay);
}

.dialog {
  display: grid;
  gap: var(--space-3);
  width: min(560px, 100%);
  max-height: calc(100vh - 64px);
  overflow-y: auto;
  padding: var(--space-4);
  box-shadow: var(--shadow-lg);
}

.pair {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: var(--space-3);
}

.pair:has(.port-field) {
  grid-template-columns: 1fr 120px;
}

.secret-field {
  position: relative;
}

.secret-field .input {
  padding-right: 36px;
}

.clear-secret {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  margin-top: var(--space-1);
  font-size: 12px;
}

.forget-key {
  justify-self: start;
}

.actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--space-2);
}
</style>
