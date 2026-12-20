# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (c) 2026 Theo-lbg

Feature: Request hardening

  Scenario: A state-changing request without the CSRF header is refused
    Given a user Alice
    When Alice sends POST "/nodes/folder" without the CSRF header
    Then the status is 403

  Scenario: A state-changing request from another site is refused even with the CSRF header
    Given a user Alice
    When Alice sends POST "/auth/logout" with header "sec-fetch-site" set to "cross-site"
    Then the status is 403
    When Alice sends POST "/auth/logout" with header "origin" set to "https://evil.example"
    Then the status is 403
    When Alice sends GET "/me" with header "sec-fetch-site" set to "cross-site"
    Then the status is 200

  Scenario: A same-origin state-changing request goes through
    Given a user Alice
    When Alice sends POST "/auth/logout" with header "sec-fetch-site" set to "same-origin"
    Then the status is 200

  Scenario: Responses carry baseline security headers
    When anonymous sends GET "/health"
    Then the response header "x-content-type-options" starts with "nosniff"
    And the response header "x-frame-options" starts with "SAMEORIGIN"
