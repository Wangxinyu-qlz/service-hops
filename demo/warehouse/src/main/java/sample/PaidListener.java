package sample;

@RocketMQMessageListener(topic = "orders", selectorExpression = "paid", consumerGroup = "shipping")
class PaidListener implements RocketMQListener<Order> {
    public void onMessage(Order order) {
        reserve(order);
    }
}
