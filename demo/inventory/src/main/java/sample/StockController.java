package sample;

@RestController
@RequestMapping("/api")
class StockController {
    @GetMapping("/items/{id}")
    public Stock get(@PathVariable String id) {
        return inventory.read(id);
    }
}
