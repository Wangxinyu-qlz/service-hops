package sample;

@FeignClient("stock")
interface Inventory {
    @GetMapping("/api/items/{sku}")
    Stock read(String sku);
}
