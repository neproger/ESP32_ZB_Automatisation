idf_component_register(SRCS "ha_wifi.c"
                       INCLUDE_DIRS "."
                       REQUIRES esp_wifi esp_netif esp_event esp_http_server lwip nvs_flash)
