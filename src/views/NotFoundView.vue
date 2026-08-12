<script setup lang="ts">
import { RouterLink } from "vue-router";

import EmptyState from "../components/EmptyState.vue";
</script>

<template>
  <EmptyState title="页面不存在" description="请从左侧导航选择一个视图。">
    <RouterLink class="button" :to="{ name: 'projects' }">返回项目列表</RouterLink>
  </EmptyState>
</template>
