       IDENTIFICATION DIVISION.
       PROGRAM-ID. RECORDS.
      * Group items are their subordinate items' bytes, a table of
      * records repeats a group, and binary items are machine words.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 PERSON.
          05 FIRST-NAME          PIC X(5) VALUE "Ada".
          05 AGE                 PIC 9(3) VALUE 36.
          05 CITY                PIC X(6) VALUE "London".
       01 PERSON-COPY            PIC X(14).
       01 PEOPLE.
          05 P OCCURS 3.
             10 P-NAME           PIC X(4).
             10 P-NUM            PIC 99.
       01 I                      PIC 9.
       01 HEADER.
          05 FILLER              PIC X(4) VALUE "HTTP".
          05 FILLER              PIC X VALUE "/".
          05 FILLER              PIC X(3) VALUE "1.1".
       01 LETTERS REDEFINES HEADER.
          05 LETTER              PIC X OCCURS 8.
       01 WORDS.
          05 W4                  BINARY-LONG VALUE 258.
          05 W2                  BINARY-SHORT UNSIGNED VALUE 65535.
          05 WB                  PIC 9(4) COMP VALUE 513.
       01 WORDS-X REDEFINES WORDS PIC X(8).
       PROCEDURE DIVISION.
           DISPLAY "[" PERSON "]"
           MOVE PERSON TO PERSON-COPY
           DISPLAY "[" PERSON-COPY "]"
           MOVE "Grace085Boston" TO PERSON
           DISPLAY FIRST-NAME "|" AGE "|" CITY
           PERFORM VARYING I FROM 1 BY 1 UNTIL I > 3
               MOVE "name" TO P-NAME(I)
               MOVE I TO P-NUM(I)
           END-PERFORM
           DISPLAY PEOPLE
           MOVE "zzzz99" TO P(2)
           DISPLAY P-NAME(2) "|" P-NUM(2) "|" PEOPLE
           DISPLAY HEADER " " LETTER(5) LETTER(1) LETTER(8)
           IF WORDS-X = X"02010000FFFF0201"
               DISPLAY "machine order, big-endian COMP"
           ELSE
               DISPLAY "wrong bytes"
           END-IF
           MOVE X"0300000001000004" TO WORDS-X
           DISPLAY W4 " " W2 " " WB
           STOP RUN.
