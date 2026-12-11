<template>
  <nav class="navbar navbar-skylight">
    <div class="container-fluid">
      <span class="navbar-brand" title="skylight">
        <img src="/images/logo-skylight-45.png" height="45" alt="skylight">
      </span>
      <ThemeToggle/>
    </div>
  </nav>
</template>

<script>
import ThemeToggle from './ThemeToggle.vue'

export default {
  components: {
    ThemeToggle,
  },
}
</script>
