package sample;

class Checkout {
    private StockClient stock;

    Stock quote(String sku) {
        return stock.find(sku);
    }
}
