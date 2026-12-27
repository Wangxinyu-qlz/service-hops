package sample;

class OrderEvents {
    private RocketMQTemplate rocketMQTemplate;

    void paid(Order event) {
        rocketMQTemplate.syncSend("orders:paid", event);
    }
}
