<script setup lang="ts">
import { computed, ref, watch } from "vue";

import { toDaemonError, type DaemonError } from "../api/errors";
import type { NotifyChannel } from "../api/generated";
import { useNotifyChannelsStore } from "../stores/notifyChannels";

const props = withDefaults(
  defineProps<{
    /** Channel being edited; `null` creates a new one. */
    channel: NotifyChannel | null;
    /** Tighter layout for narrow places such as the process detail pane. */
    compact?: boolean;
  }>(),
  { compact: false },
);

const emit = defineEmits<{
  saved: [channel: NotifyChannel];
  cancel: [];
}>();

const channels = useNotifyChannelsStore();

const name = ref("");
const webhookUrl = ref("");
const secret = ref("");
const busy = ref(false);
const remoteError = ref<DaemonError | null>(null);
const touched = ref(false);

watch(
  () => props.channel,
  (channel) => {
    name.value = channel?.name ?? "";
    webhookUrl.value = channel?.webhookUrl ?? "";
    secret.value = channel?.secret ?? "";
    remoteError.value = null;
    touched.value = false;
  },
  { immediate: true },
);

const localErrors = computed(() => {
  const found: Record<string, string> = {};
  if (name.value.trim() === "") {
    found["name"] = "给渠道起个名字，比如「运维群」";
  }
  const url = webhookUrl.value.trim();
  if (url === "") {
    found["webhookUrl"] = "填写钉钉机器人的 Webhook 地址";
  } else if (!isDingtalkWebhook(url)) {
    found["webhookUrl"] = "需要是 https 的钉钉机器人地址";
  }
  return found;
});

/** Mirrors the daemon check: a substring test passed hosts like evil.com/?dingtalk.com. */
function isDingtalkWebhook(url: string): boolean {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return false;
  }
  const host = parsed.hostname.toLowerCase();
  return (
    parsed.protocol === "https:" &&
    parsed.username === "" &&
    parsed.password === "" &&
    (host === "dingtalk.com" || host.endsWith(".dingtalk.com")) &&
    parsed.pathname.startsWith("/robot/send")
  );
}

const isValid = computed(() => Object.keys(localErrors.value).length === 0);

function errorFor(field: "name" | "webhookUrl" | "secret"): string | null {
  const local = localErrors.value[field];
  if (local !== undefined) {
    return touched.value ? local : null;
  }
  return remoteError.value?.field === field ? remoteError.value.message : null;
}

const generalError = computed(() =>
  remoteError.value !== null && remoteError.value.field === undefined
    ? remoteError.value.message
    : null,
);

async function submit(): Promise<void> {
  touched.value = true;
  if (!isValid.value || busy.value) {
    return;
  }
  busy.value = true;
  remoteError.value = null;
  const payload = {
    name: name.value.trim(),
    webhookUrl: webhookUrl.value.trim(),
    secret: secret.value.trim() || null,
  };
  try {
    const saved =
      props.channel === null
        ? await channels.create(payload)
        : await channels.update({ channelId: props.channel.id, ...payload });
    emit("saved", saved);
  } catch (caught) {
    remoteError.value = toDaemonError(caught);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <form
    class="channel-form"
    :class="{ 'is-compact': compact }"
    :aria-label="channel === null ? '新增通知渠道' : '编辑通知渠道'"
    @submit.prevent="submit"
  >
    <h3 v-if="!compact" class="form-title">{{ channel === null ? "新增渠道" : `编辑「${channel.name}」` }}</h3>
    <div class="field">
      <label for="channel-name">名称</label>
      <input
        id="channel-name"
        v-model="name"
        class="input"
        type="text"
        maxlength="64"
        autocomplete="off"
        placeholder="运维群"
        :aria-invalid="errorFor('name') !== null"
      />
      <p v-if="errorFor('name')" class="field-error">{{ errorFor("name") }}</p>
    </div>
    <div class="field">
      <label for="channel-webhook">钉钉自定义机器人 Webhook</label>
      <input
        id="channel-webhook"
        v-model="webhookUrl"
        class="input"
        type="password"
        autocomplete="off"
        placeholder="https://oapi.dingtalk.com/robot/send?access_token=…"
        :aria-invalid="errorFor('webhookUrl') !== null"
      />
      <p v-if="errorFor('webhookUrl')" class="field-error">{{ errorFor("webhookUrl") }}</p>
      <p v-else class="field-hint">
        安全方式若是「自定义关键词」，必须包含 <strong>Project Console</strong>；若只放行
        IP，请加上被看守服务器的出口地址。
      </p>
    </div>
    <div class="field">
      <label for="channel-secret">加签密钥（可选）</label>
      <input
        id="channel-secret"
        v-model="secret"
        class="input"
        type="password"
        autocomplete="off"
        :aria-invalid="errorFor('secret') !== null"
      />
      <p v-if="errorFor('secret')" class="field-error">{{ errorFor("secret") }}</p>
    </div>
    <div class="form-actions">
      <p v-if="generalError" class="field-error" role="alert">{{ generalError }}</p>
      <span class="spacer"></span>
      <button type="button" class="button" :class="{ 'button--small': compact }" :disabled="busy" @click="emit('cancel')">
        取消
      </button>
      <button
        type="submit"
        class="button button--primary"
        :class="{ 'button--small': compact }"
        :disabled="busy || (touched && !isValid)"
      >
        {{ busy ? "保存中…" : channel === null ? "添加渠道" : "保存渠道" }}
      </button>
    </div>
  </form>
</template>

<style scoped>
.channel-form {
  display: grid;
  gap: var(--space-3);
  padding: var(--space-3);
  border-radius: var(--radius-sm);
  background: var(--surface-sunken);
}

.channel-form.is-compact {
  gap: var(--space-2);
  padding: var(--space-2);
}

.form-title {
  margin: 0;
  font-size: 13px;
  font-weight: 700;
}

.is-compact .field > label {
  font-size: 11px;
}

.is-compact .input {
  min-height: 28px;
  font-size: 12px;
}

.is-compact .field-hint {
  font-size: 11px;
}

.form-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}

.form-actions .field-error {
  flex-basis: 100%;
  margin: 0;
}
</style>
