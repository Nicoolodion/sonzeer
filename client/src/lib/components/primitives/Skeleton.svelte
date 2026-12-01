<script lang="ts">
  let {
    width = '100%',
    height = '16px',
    radius = '8px'
  }: { width?: string; height?: string; radius?: string } = $props();
</script>

<span class="skeleton" style={`width:${width};height:${height};border-radius:${radius}`}>
  <span class="skeleton-shimmer"></span>
</span>
