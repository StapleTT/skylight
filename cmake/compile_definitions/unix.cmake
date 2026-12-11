# unix specific compile definitions
# put anything here that applies to both linux and macos

list(APPEND SKYLIGHT_EXTERNAL_LIBRARIES
        ${CURL_LIBRARIES})

# add install prefix to assets path if not already there
if(NOT APPLE AND NOT SKYLIGHT_ASSETS_DIR MATCHES "^${CMAKE_INSTALL_PREFIX}")
    set(SKYLIGHT_ASSETS_DIR "${CMAKE_INSTALL_PREFIX}/${SKYLIGHT_ASSETS_DIR}")
endif()
