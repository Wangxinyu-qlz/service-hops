<script setup>
const stock = await axios.get(`/api/items/${sku}`)
const report = await fetch('/api/batch/process', { method: 'POST' })
</script>
