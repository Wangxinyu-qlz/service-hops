package sample;

@FeignClient(name = "stock", path = "/api")
public interface StockClient {
    @GetMapping("/items/{sku}")
    Stock find(@PathVariable String sku);
}
